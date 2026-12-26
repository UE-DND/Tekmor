use crate::error::{OchetosError, Result};
use crate::firmware::FirmwareSection;
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadSegment {
    pub address: u32,
    pub file_bytes: Range<usize>,
    pub executable: bool,
}

fn fits(offset: usize, len: usize, total: usize) -> bool {
    offset.checked_add(len).is_some_and(|end| end <= total)
}

pub fn load_segments(data: &[u8]) -> Result<Vec<LoadSegment>> {
    if data.len() < 52
        || data[..7] != [0x7f, b'E', b'L', b'F', 1, 1, 1]
        || word16(data, 16) != 2
        || word16(data, 18) != 40
        || word32(data, 20) != 1
        || word16(data, 40) != 52
    {
        return Err(OchetosError::tr("core.image.invalidARMELF"));
    }

    let table = word32(data, 28) as usize;
    let header_size = word16(data, 42) as usize;
    let count = word16(data, 44) as usize;
    if header_size != 32
        || count == 0
        || table < 52
        || !fits(table, count * header_size, data.len())
    {
        return Err(OchetosError::tr("core.firmware.incompleteProgramHeaders"));
    }

    let mut segments = Vec::new();
    for index in 0..count {
        let header = table + index * header_size;
        if word32(data, header) != 1 {
            // PT_LOAD
            continue;
        }
        let length = word32(data, header + 16) as usize;
        if length == 0 {
            continue;
        }
        let offset = word32(data, header + 4) as usize;
        let memsz = word32(data, header + 20) as usize;
        if !fits(offset, length, data.len()) || length > memsz {
            return Err(OchetosError::tr("core.image.truncatedLoadSegment"));
        }
        // Physical load address (p_paddr), including Flash initializer for RAM `.data`.
        let address = word32(data, header + 12);
        let executable = (word32(data, header + 24) & 1) != 0;
        segments.push(LoadSegment {
            address,
            file_bytes: offset..(offset + length),
            executable,
        });
    }
    Ok(segments)
}

/// Extracts allocated ELF sections; returns `None` if section headers are absent or malformed.
#[must_use]
pub fn sections(data: &[u8]) -> Option<Vec<FirmwareSection>> {
    let offset = word32(data, 32) as usize;
    let stride = word16(data, 46) as usize;
    let count = word16(data, 48) as usize;
    let names_index = word16(data, 50) as usize;
    if stride != 40
        || count == 0
        || offset < 52
        || !fits(offset, count * stride, data.len())
        || !(1..count).contains(&names_index)
    {
        return None;
    }

    let names_header = offset + names_index * stride;
    let names_offset = word32(data, names_header + 16) as usize;
    let names_size = word32(data, names_header + 20) as usize;
    if word32(data, names_header + 4) != 3
        || names_size == 0
        || !fits(names_offset, names_size, data.len())
    {
        return None;
    }

    let names_end = names_offset + names_size;
    let mut out = Vec::new();
    for index in 1..count {
        let header = offset + index * stride;
        let flags = word32(data, header + 8);
        let size = word32(data, header + 20) as usize;
        if (flags & 2) == 0 || size == 0 {
            continue; // SHF_ALLOC
        }
        let name_idx = names_offset + word32(data, header) as usize;
        let address = u64::from(word32(data, header + 12));
        let sh_type = word32(data, header + 4);
        let file_offset = word32(data, header + 16) as usize;
        if name_idx >= names_end {
            return None;
        }
        let nul_rel = data[name_idx..names_end].iter().position(|&b| b == 0)?;
        if address + (size as u64) > (1u64 << 32) {
            return None;
        }
        if sh_type != 8 && !fits(file_offset, size, data.len()) {
            return None;
        }
        let name = std::str::from_utf8(&data[name_idx..name_idx + nul_rel])
            .ok()?
            .to_string();
        out.push(FirmwareSection {
            index,
            name,
            address,
            bytes: size,
        });
    }
    Some(out)
}

#[must_use]
pub const fn word32(data: &[u8], index: usize) -> u32 {
    u32::from_le_bytes([
        data[index],
        data[index + 1],
        data[index + 2],
        data[index + 3],
    ])
}

const fn word16(data: &[u8], index: usize) -> u16 {
    u16::from_le_bytes([data[index], data[index + 1]])
}
