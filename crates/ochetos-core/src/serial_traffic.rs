use crate::error::{ErrorCode, OchetosError, Result};
use crate::firmware_image::hex_digit;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const HEX_DIGITS: &[u8; 16] = b"0123456789ABCDEF";

/// Serial composer display/encoding format.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SerialFormat {
    #[default]
    Text,
    Hex,
}

/// Line ending appended to transmitted serial commands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SerialLineEnding {
    #[default]
    #[serde(rename = "None")]
    None,
    #[serde(rename = "\\n")]
    Lf,
    #[serde(rename = "\\r")]
    Cr,
    #[serde(rename = "\\r\\n")]
    CrLf,
}

impl SerialLineEnding {
    pub const ALL: [Self; 4] = [Self::None, Self::Lf, Self::Cr, Self::CrLf];

    #[must_use]
    pub const fn raw_value(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Lf => "\\n",
            Self::Cr => "\\r",
            Self::CrLf => "\\r\\n",
        }
    }

    #[must_use]
    pub const fn bytes(self) -> &'static [u8] {
        match self {
            Self::None => b"",
            Self::Lf => b"\n",
            Self::Cr => b"\r",
            Self::CrLf => b"\r\n",
        }
    }
}

/// One serial command payload definition (text or whitespace-separated HEX pairs).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SerialCommand {
    pub input: String,
    pub format: SerialFormat,
    pub line_ending: SerialLineEnding,
}

impl SerialCommand {
    /// Maximum encoded payload size, including line endings, for all send formats.
    pub const MAX_BYTES: usize = 64 * 1024;

    /// Formats a byte slice as uppercase space-separated hexadecimal pairs.
    #[must_use]
    pub fn format_hex(bytes: &[u8]) -> String {
        let mut out = String::with_capacity(bytes.len() * 3);
        for (idx, &b) in bytes.iter().enumerate() {
            if idx > 0 {
                out.push(' ');
            }
            out.push(HEX_DIGITS[(b >> 4) as usize] as char);
            out.push(HEX_DIGITS[(b & 0x0F) as usize] as char);
        }
        out
    }

    /// Returns a compact human-readable representation for local TX echo in text mode.
    #[must_use]
    pub fn echo_text(&self, encoded_bytes: &[u8]) -> String {
        match self.format {
            SerialFormat::Text => {
                if self.input.is_empty() {
                    self.line_ending.raw_value().to_string()
                } else {
                    self.input.clone()
                }
            }
            SerialFormat::Hex => Self::format_hex(encoded_bytes),
        }
    }

    /// Encodes one command, including its selected line ending, up to 64 KiB.
    pub fn payload(&self) -> Result<Vec<u8>> {
        let invalid_size =
            || OchetosError::coded(ErrorCode::InvalidArgs, "core.serial.invalidPayloadSize");
        let capacity = Self::MAX_BYTES - self.line_ending.bytes().len();
        let mut bytes = match self.format {
            SerialFormat::Text if self.input.len() > capacity => return Err(invalid_size()),
            SerialFormat::Text => self.input.as_bytes().to_vec(),
            SerialFormat::Hex => {
                let mut parsed = Vec::new();
                for group in self.input.split_whitespace() {
                    let digits = group.as_bytes();
                    if !digits.len().is_multiple_of(2) {
                        return Err(OchetosError::coded(
                            ErrorCode::InvalidArgs,
                            "core.serial.invalidHEX",
                        ));
                    }
                    if digits.len() / 2 > capacity - parsed.len() {
                        return Err(invalid_size());
                    }
                    for pair in digits.as_chunks::<2>().0 {
                        let (Some(hi), Some(lo)) = (hex_digit(pair[0]), hex_digit(pair[1])) else {
                            return Err(OchetosError::coded(
                                ErrorCode::InvalidArgs,
                                "core.serial.invalidHEX",
                            ));
                        };
                        parsed.push((hi << 4) | lo);
                    }
                }
                parsed
            }
        };
        bytes.extend_from_slice(self.line_ending.bytes());
        if bytes.is_empty() {
            return Err(invalid_size());
        }
        Ok(bytes)
    }
}

/// Saved serial command preset for one-click sending from the serial composer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SerialSnippet {
    pub id: Uuid,
    pub name: String,
    pub command: SerialCommand,
}

/// Formats a byte stream as uppercase hexadecimal with 16 bytes per row.
#[derive(Clone, Debug, Default)]
pub struct SerialHexView {
    column: usize,
}

impl SerialHexView {
    #[must_use]
    pub const fn new() -> Self {
        Self { column: 0 }
    }

    pub fn append(&mut self, bytes: &[u8]) -> String {
        let mut out = String::with_capacity(bytes.len() * 3);
        for &byte in bytes {
            if self.column != 0 {
                out.push(' ');
            }
            out.push(HEX_DIGITS[(byte >> 4) as usize] as char);
            out.push(HEX_DIGITS[(byte & 0x0F) as usize] as char);
            self.column += 1;
            if self.column == 16 {
                out.push('\n');
                self.column = 0;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_text_and_hex_commands_and_enforces_size_bounds() {
        let cmd = SerialCommand {
            input: "AT".into(),
            format: SerialFormat::Text,
            line_ending: SerialLineEnding::CrLf,
        };
        assert_eq!(cmd.payload().unwrap(), b"AT\r\n");

        let hex_cmd = SerialCommand {
            input: "01 ab FF".into(),
            format: SerialFormat::Hex,
            line_ending: SerialLineEnding::None,
        };
        assert_eq!(hex_cmd.payload().unwrap(), vec![0x01, 0xAB, 0xFF]);

        let odd_hex = SerialCommand {
            input: "01 A".into(),
            format: SerialFormat::Hex,
            line_ending: SerialLineEnding::None,
        };
        assert!(odd_hex.payload().is_err());

        let empty = SerialCommand::default();
        assert!(empty.payload().is_err());
    }

    #[test]
    fn payload_budget_includes_line_endings_for_text_and_grouped_hex() {
        let mut cmd = SerialCommand {
            input: "x".repeat(SerialCommand::MAX_BYTES - 2),
            line_ending: SerialLineEnding::CrLf,
            ..SerialCommand::default()
        };
        assert_eq!(cmd.payload().unwrap().len(), SerialCommand::MAX_BYTES);
        cmd.input.push('!');
        assert_eq!(cmd.payload().unwrap_err().code(), ErrorCode::InvalidArgs);
        cmd.format = SerialFormat::Hex;
        cmd.input = "ff ".repeat(SerialCommand::MAX_BYTES - 2);
        assert!(cmd.payload().unwrap().ends_with(b"\xff\r\n"));
        cmd.input.push_str("00");
        assert_eq!(cmd.payload().unwrap_err().code(), ErrorCode::InvalidArgs);
    }

    #[test]
    fn serial_hex_view_wraps_at_16_bytes() {
        let mut view = SerialHexView::new();
        let data: Vec<u8> = (0..18).collect();
        let formatted = view.append(&data);
        let lines: Vec<&str> = formatted.lines().collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0], "00 01 02 03 04 05 06 07 08 09 0A 0B 0C 0D 0E 0F");
        assert_eq!(lines[1], "10 11");
    }
}
