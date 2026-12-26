use crate::arm_elf32;
use crate::error::{ErrorCode, OchetosError, Result};
use crate::firmware::FirmwareSection;
use std::ops::Range;
use std::path::Path;

const MAX_FIRMWARE_FILE_BYTES: u64 = 64 * 1024 * 1024;
const ADDRESS_LIMIT: u64 = 1u64 << 32;
const HEX_DIGITS: &[u8; 16] = b"0123456789ABCDEF";

/// File-backed firmware bytes and their physical load addresses. Gaps are left unwritten.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FirmwareImage {
    pub segments: Vec<Segment>,
    pub binary_address: Option<u64>,
    pub sections: Option<Vec<FirmwareSection>>,
    executable_ranges: Option<Vec<Range<u64>>>,
}

/// Contiguous byte block at a physical load address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    pub address: u64,
    pub bytes: Vec<u8>,
}

impl Segment {
    #[must_use]
    pub const fn range(&self) -> Range<u64> {
        self.address..(self.address + self.bytes.len() as u64)
    }
}

impl FirmwareImage {
    pub const STANDARD_FLASH_START: u64 = 0x0800_0000;

    /// Parses a `0x`-prefixed 32-bit hexadecimal load address.
    #[must_use]
    pub fn parse_load_address(input: &str) -> Option<u64> {
        let trimmed = input.trim();
        let hex_digits = trimmed
            .strip_prefix("0x")
            .or_else(|| trimmed.strip_prefix("0X"))?;
        if hex_digits.is_empty()
            || hex_digits.len() > 8
            || !hex_digits.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return None;
        }
        u32::from_str_radix(hex_digits, 16).ok().map(u64::from)
    }

    /// Loads and parses a firmware file (`.elf`, `.axf`, `.out`, `.hex`, or `.bin`).
    pub fn from_file(path: &Path, binary_address: Option<u64>) -> Result<Self> {
        let canonical = std::fs::canonicalize(path)
            .map_err(|_| OchetosError::coded(ErrorCode::InvalidConfig, "core.image.invalidFile"))?;
        let meta = std::fs::metadata(&canonical)
            .map_err(|_| OchetosError::coded(ErrorCode::InvalidConfig, "core.image.invalidFile"))?;
        if !meta.is_file() || !(1..=MAX_FIRMWARE_FILE_BYTES).contains(&meta.len()) {
            return Err(OchetosError::coded(
                ErrorCode::InvalidConfig,
                "core.image.invalidFile",
            ));
        }
        let data = std::fs::read(&canonical)?;
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        Self::from_bytes(&data, ext, binary_address)
    }

    /// Parses firmware bytes for the given `format` extension.
    pub fn from_bytes(data: &[u8], format: &str, binary_address: Option<u64>) -> Result<Self> {
        if data.is_empty() || data.len() as u64 > MAX_FIRMWARE_FILE_BYTES {
            return Err(OchetosError::coded(
                ErrorCode::InvalidConfig,
                "core.image.invalidFile",
            ));
        }
        let fmt = format.to_ascii_lowercase();
        let stored_binary_address = if fmt == "bin" { binary_address } else { None };
        let (mut raw_segments, sections, executable_ranges) = match fmt.as_str() {
            "elf" | "axf" | "out" => {
                let loads = arm_elf32::load_segments(data)?;
                let segs: Vec<Segment> = loads
                    .iter()
                    .map(|seg| Segment {
                        address: u64::from(seg.address),
                        bytes: data[seg.file_bytes.clone()].to_vec(),
                    })
                    .collect();
                let execs: Vec<Range<u64>> = loads
                    .iter()
                    .filter(|s| s.executable)
                    .map(|s| {
                        u64::from(s.address)..(u64::from(s.address) + s.file_bytes.len() as u64)
                    })
                    .collect();
                (segs, arm_elf32::sections(data), Some(execs))
            }
            "hex" => (Self::hex_segments(data)?, None, None),
            "bin" => {
                let Some(addr) = binary_address.filter(|&a| a < ADDRESS_LIMIT) else {
                    return Err(OchetosError::coded(
                        ErrorCode::MissingBinaryAddress,
                        "core.image.missingBinaryAddress",
                    ));
                };
                (
                    vec![Segment {
                        address: addr,
                        bytes: data.to_vec(),
                    }],
                    None,
                    None,
                )
            }
            _ => {
                return Err(OchetosError::coded(
                    ErrorCode::InvalidConfig,
                    "core.image.unsupportedFormat",
                ));
            }
        };

        if raw_segments.is_empty() {
            return Err(OchetosError::coded(
                ErrorCode::InvalidConfig,
                "core.image.noWritableData",
            ));
        }

        raw_segments.sort_by_key(|s| s.address);
        let mut prev_end = 0u64;
        for seg in &raw_segments {
            if seg.bytes.is_empty() || seg.address < prev_end || seg.range().end > ADDRESS_LIMIT {
                return Err(OchetosError::coded(
                    ErrorCode::InvalidConfig,
                    "core.image.invalidSegments",
                ));
            }
            prev_end = seg.range().end;
        }

        Ok(Self {
            segments: raw_segments,
            binary_address: stored_binary_address,
            sections,
            executable_ranges,
        })
    }

    #[must_use]
    pub fn byte_count(&self) -> usize {
        self.segments.iter().map(|s| s.bytes.len()).sum()
    }

    #[must_use]
    pub fn ranges(&self) -> Vec<Range<u64>> {
        let mut ranges: Vec<Range<u64>> = Vec::new();
        for seg in &self.segments {
            if let Some(last) = ranges.last_mut()
                && last.end == seg.address
            {
                last.end = seg.range().end;
            } else {
                ranges.push(seg.range());
            }
        }
        ranges
    }

    /// A Flash vector table that refers to an MSP and Thumb reset handler in the image.
    #[must_use]
    pub fn application_start_address(&self) -> Option<u64> {
        let address = if let Some(ref sections) = self.sections {
            let vectors: Vec<&FirmwareSection> = sections
                .iter()
                .filter(|s| s.name == ".isr_vector" && s.bytes >= 8)
                .collect();
            if vectors.len() != 1 {
                return None;
            }
            vectors[0].address
        } else {
            Self::STANDARD_FLASH_START
        };
        if address < Self::STANDARD_FLASH_START || !address.is_multiple_of(128) {
            return None;
        }

        let mut vector = Vec::with_capacity(8);
        let mut next_address = address;
        for seg in &self.segments {
            if seg.range().contains(&next_address) {
                let offset = (next_address - seg.address) as usize;
                let take = (8 - vector.len()).min(seg.bytes.len() - offset);
                vector.extend_from_slice(&seg.bytes[offset..offset + take]);
                next_address += take as u64;
                if vector.len() == 8 {
                    break;
                }
            }
        }
        if vector.len() != 8 {
            return None;
        }
        let stack = arm_elf32::word32(&vector, 0);
        let reset = u64::from(arm_elf32::word32(&vector, 4));
        let code = reset & !1;
        let valid_stack = stack.is_multiple_of(4)
            && ((0x1000_0004..=0x1008_0000).contains(&stack)
                || (0x2000_0004..0x4000_0000).contains(&stack));
        let exec = self
            .executable_ranges
            .clone()
            .unwrap_or_else(|| self.ranges());
        let valid_reset = (reset & 1) == 1
            && code >= address + 8
            && exec
                .iter()
                .any(|r| r.contains(&code) && r.contains(&(code + 1)));
        (valid_stack && valid_reset).then_some(address)
    }

    pub fn validate_internal_flash(&self, capacity: Option<usize>) -> Result<()> {
        let Some(cap) = capacity.filter(|&c| c > 0) else {
            return Err(OchetosError::tr("core.image.unknownFlashCapacity"));
        };
        let cap_u64 = cap as u64;
        if cap_u64 > ADDRESS_LIMIT - Self::STANDARD_FLASH_START {
            return Err(OchetosError::tr("core.image.unknownFlashCapacity"));
        }
        let end = Self::STANDARD_FLASH_START + cap_u64;
        if let Some(invalid) = self
            .ranges()
            .into_iter()
            .find(|r| r.start < Self::STANDARD_FLASH_START || r.end > end)
        {
            return Err(OchetosError::tr_args(
                "core.image.addressOutOfFlash",
                &[
                    &Self::address_label(&invalid),
                    &Self::address_label(&(Self::STANDARD_FLASH_START..end)),
                ],
            ));
        }
        Ok(())
    }

    #[must_use]
    pub fn address_label(range: &Range<u64>) -> String {
        format!("0x{:08X}–0x{:08X}", range.start, range.end - 1)
    }

    /// Exports a contiguous raw binary image spanning lowest to highest load address, filling gaps.
    pub fn flat_binary(&self, fill_byte: u8) -> Result<(u64, Vec<u8>)> {
        let (Some(first), Some(last)) = (self.segments.first(), self.segments.last()) else {
            return Err(OchetosError::tr("core.image.noWritableData"));
        };
        let span = last.range().end - first.address;
        if span == 0 {
            return Err(OchetosError::tr("core.image.invalidSegments"));
        }
        if span > MAX_FIRMWARE_FILE_BYTES {
            return Err(OchetosError::tr("core.image.flatBinarySpanTooLarge"));
        }
        let mut output = vec![fill_byte; span as usize];
        for seg in &self.segments {
            let start = (seg.address - first.address) as usize;
            output[start..start + seg.bytes.len()].copy_from_slice(&seg.bytes);
        }
        Ok((first.address, output))
    }

    /// Serializes all segments as standard Intel HEX with 32-byte data records.
    #[must_use]
    pub fn intel_hex(&self) -> Vec<u8> {
        let mut output = Vec::new();
        let mut upper_address: Option<u64> = None;
        for seg in &self.segments {
            let mut address = seg.address;
            let mut offset = 0usize;
            while offset < seg.bytes.len() {
                let upper = address >> 16;
                if upper_address != Some(upper) {
                    Self::append_record(4, 0, &[(upper >> 8) as u8, upper as u8], &mut output);
                    upper_address = Some(upper);
                }
                let low = (address & 0xFFFF) as usize;
                let count = 32.min(seg.bytes.len() - offset).min(0x10000 - low);
                Self::append_record(
                    0,
                    low as u16,
                    &seg.bytes[offset..offset + count],
                    &mut output,
                );
                address += count as u64;
                offset += count;
            }
        }
        Self::append_record(1, 0, &[], &mut output);
        output
    }

    fn append_record(rec_type: u8, address: u16, bytes: &[u8], output: &mut Vec<u8>) {
        output.push(b':');
        let mut checksum = 0u8;
        let push_byte = |b: u8, out: &mut Vec<u8>| {
            out.push(HEX_DIGITS[(b >> 4) as usize]);
            out.push(HEX_DIGITS[(b & 0x0F) as usize]);
            b
        };
        checksum = checksum.wrapping_add(push_byte(bytes.len() as u8, output));
        checksum = checksum.wrapping_add(push_byte((address >> 8) as u8, output));
        checksum = checksum.wrapping_add(push_byte(address as u8, output));
        checksum = checksum.wrapping_add(push_byte(rec_type, output));
        for &b in bytes {
            checksum = checksum.wrapping_add(push_byte(b, output));
        }
        push_byte(0u8.wrapping_sub(checksum), output);
        output.push(b'\n');
    }

    fn hex_segments(data: &[u8]) -> Result<Vec<Segment>> {
        let Ok(contents) = std::str::from_utf8(data) else {
            return Err(OchetosError::tr("core.image.invalidHexEncoding"));
        };
        let mut base = 0u64;
        let mut ended = false;
        let mut segments = Vec::new();
        for (index, line) in contents.lines().enumerate() {
            if line.is_empty() {
                continue;
            }
            let invalid = || {
                OchetosError::tr_args(
                    "core.image.invalidHexRecord",
                    &[(index + 1).to_string().as_str()],
                )
            };
            let text = line.as_bytes();
            if ended
                || text.first() != Some(&b':')
                || !(11..=521).contains(&text.len())
                || text.len().is_multiple_of(2)
            {
                return Err(invalid());
            }
            let mut bytes = Vec::with_capacity((text.len() - 1) / 2);
            for pair in text[1..].as_chunks::<2>().0 {
                let (Some(hi), Some(lo)) = (hex_digit(pair[0]), hex_digit(pair[1])) else {
                    return Err(invalid());
                };
                bytes.push((hi << 4) | lo);
            }
            let count = bytes[0] as usize;
            let address = (usize::from(bytes[1]) << 8) | usize::from(bytes[2]);
            let sum = bytes.iter().copied().fold(0u8, u8::wrapping_add);
            if bytes.len() != count + 5 || sum != 0 {
                return Err(invalid());
            }
            match bytes[3] {
                0 => {
                    if address + count > 0x10000 {
                        return Err(invalid());
                    }
                    if count > 0 {
                        segments.push(Segment {
                            address: base + address as u64,
                            bytes: bytes[4..4 + count].to_vec(),
                        });
                    }
                }
                1 => {
                    if count != 0 || address != 0 {
                        return Err(invalid());
                    }
                    ended = true;
                }
                2 | 4 => {
                    if count != 2 || address != 0 {
                        return Err(invalid());
                    }
                    let ext = (u64::from(bytes[4]) << 8) | u64::from(bytes[5]);
                    base = ext << if bytes[3] == 2 { 4 } else { 16 };
                }
                3 | 5 => {
                    if count != 4 || address != 0 {
                        return Err(invalid());
                    }
                }
                _ => return Err(invalid()),
            }
        }
        if !ended {
            return Err(OchetosError::tr("core.image.missingHexEOF"));
        }
        Ok(segments)
    }
}

#[must_use]
pub fn hex_digit(byte: u8) -> Option<u8> {
    (byte as char).to_digit(16).map(|d| d as u8)
}

#[cfg(test)]
pub(crate) mod test_helpers {
    pub fn make_test_elf(stack: u32, reset: u32) -> Vec<u8> {
        // Minimal valid 32-bit ARM ELF (52-byte header + 32-byte PHDR + 16-byte payload)
        let mut elf = vec![0u8; 0x110];
        elf[0..7].copy_from_slice(&[0x7f, b'E', b'L', b'F', 1, 1, 1]);
        elf[16..18].copy_from_slice(&2u16.to_le_bytes()); // ET_EXEC
        elf[18..20].copy_from_slice(&40u16.to_le_bytes()); // EM_ARM
        elf[20..24].copy_from_slice(&1u32.to_le_bytes()); // EV_CURRENT
        elf[28..32].copy_from_slice(&52u32.to_le_bytes()); // e_phoff
        elf[40..42].copy_from_slice(&52u16.to_le_bytes()); // e_ehsize
        elf[42..44].copy_from_slice(&32u16.to_le_bytes()); // e_phentsize
        elf[44..46].copy_from_slice(&1u16.to_le_bytes()); // e_phnum

        let ph = 52;
        elf[ph..ph + 4].copy_from_slice(&1u32.to_le_bytes()); // PT_LOAD
        elf[ph + 4..ph + 8].copy_from_slice(&0x100u32.to_le_bytes()); // p_offset
        elf[ph + 8..ph + 12].copy_from_slice(&0x0800_0000u32.to_le_bytes()); // p_vaddr
        elf[ph + 12..ph + 16].copy_from_slice(&0x0800_0000u32.to_le_bytes()); // p_paddr
        elf[ph + 16..ph + 20].copy_from_slice(&16u32.to_le_bytes()); // p_filesz
        elf[ph + 20..ph + 24].copy_from_slice(&16u32.to_le_bytes()); // p_memsz
        elf[ph + 24..ph + 28].copy_from_slice(&5u32.to_le_bytes()); // PF_R | PF_X

        elf[0x100..0x104].copy_from_slice(&stack.to_le_bytes());
        elf[0x104..0x108].copy_from_slice(&reset.to_le_bytes());
        elf
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_elf_validates_vector_table_and_roundtrips_intel_hex() {
        let elf = test_helpers::make_test_elf(0x2000_C000, 0x0800_000D);
        let img = FirmwareImage::from_bytes(&elf, "elf", None).unwrap();
        assert_eq!(img.byte_count(), 16);
        assert_eq!(img.application_start_address(), Some(0x0800_0000));
        assert!(img.validate_internal_flash(Some(64 * 1024)).is_ok());

        let hex_bytes = img.intel_hex();
        let reparsed = FirmwareImage::from_bytes(&hex_bytes, "hex", None).unwrap();
        assert_eq!(reparsed.segments, img.segments);
    }

    #[test]
    fn enforces_binary_address_and_flash_bounds() {
        assert!(FirmwareImage::from_bytes(&[1, 2, 3], "bin", None).is_err());
        let img = FirmwareImage::from_bytes(&[1, 2, 3, 4], "bin", Some(0x0800_0000)).unwrap();
        assert!(img.validate_internal_flash(Some(4)).is_ok());
        assert!(img.validate_internal_flash(Some(2)).is_err());
    }
}
