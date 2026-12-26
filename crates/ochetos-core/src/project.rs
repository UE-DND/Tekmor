use crate::error::{ErrorCode, OchetosError, Result};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path};

/// Target programming transport.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FlashMethod {
    #[default]
    Uart,
    Swd,
    Dfu,
}

/// SWD connection strategy used when reading, programming, or erasing targets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SwdConnectMode {
    #[default]
    Normal,
    UnderReset,
}

/// Connection parameters passed to `STM32CubeProgrammer` for SWD and UART operations.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlashOptions {
    pub swd_mode: SwdConnectMode,
    pub swd_frequency_khz: Option<u32>,
    pub uart_baud_rate: u32,
}

impl FlashOptions {
    /// Supported SWD frequencies in kHz (`None` lets ST-LINK auto-select its default clock).
    pub const SWD_FREQUENCIES_KHZ: [u32; 6] = [4000, 1800, 950, 480, 240, 125];
    /// Supported UART ROM bootloader baud rates.
    pub const UART_BAUD_RATES: [u32; 4] = [57600, 115_200, 230_400, 460_800];

    /// Validates that selected SWD frequency and UART bootloader baud rate are supported.
    pub fn validate(&self) -> Result<()> {
        let valid_freq = self
            .swd_frequency_khz
            .is_none_or(|freq| Self::SWD_FREQUENCIES_KHZ.contains(&freq));
        if valid_freq && Self::UART_BAUD_RATES.contains(&self.uart_baud_rate) {
            Ok(())
        } else {
            Err(OchetosError::coded(
                ErrorCode::InvalidConfig,
                "core.flash.invalidOptions",
            ))
        }
    }
}

impl Default for FlashOptions {
    fn default() -> Self {
        Self {
            swd_mode: SwdConnectMode::Normal,
            swd_frequency_khz: None,
            uart_baud_rate: 57600,
        }
    }
}

/// Build type passed to `CMake` when configuring projects without a configure preset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CMakeBuildType {
    #[default]
    Debug,
    Release,
    RelWithDebInfo,
    MinSizeRel,
}

impl CMakeBuildType {
    pub const ALL: [Self; 4] = [
        Self::Debug,
        Self::Release,
        Self::RelWithDebInfo,
        Self::MinSizeRel,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Debug => "Debug",
            Self::Release => "Release",
            Self::RelWithDebInfo => "RelWithDebInfo",
            Self::MinSizeRel => "MinSizeRel",
        }
    }
}

/// Serial parity setting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Parity {
    #[default]
    None,
    Even,
    Odd,
}

impl Parity {
    pub const ALL: [Self; 3] = [Self::None, Self::Even, Self::Odd];
}

/// Serial port communication settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SerialSettings {
    pub baud: u32,
    pub parity: Parity,
    pub stop_bits: u8,
}

impl SerialSettings {
    pub const BAUD_RATES: [u32; 12] = [
        1200, 2400, 4800, 9600, 19200, 38400, 57600, 115_200, 230_400, 460_800, 921_600, 1_000_000,
    ];

    pub fn validate(&self) -> Result<()> {
        if Self::BAUD_RATES.contains(&self.baud) && matches!(self.stop_bits, 1 | 2) {
            Ok(())
        } else {
            Err(OchetosError::coded(
                ErrorCode::InvalidConfig,
                "core.serial.invalidSettings",
            ))
        }
    }
}

impl Default for SerialSettings {
    fn default() -> Self {
        Self {
            baud: 115_200,
            parity: Parity::None,
            stop_bits: 1,
        }
    }
}

/// Project-scoped `CMake` configuration.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CMakeSettings {
    pub configure_preset: Option<String>,
    pub target: Option<String>,
    pub toolchain_file: Option<String>,
    pub build_type: CMakeBuildType,
}

impl CMakeSettings {
    /// Rejects a selected preset that is absent from `CMake`'s current configure preset list.
    pub fn validate_configure_preset(&self, presets: &[String]) -> Result<()> {
        if let Some(ref preset) = self.configure_preset
            && !presets.contains(preset)
        {
            return Err(OchetosError::coded_args(
                ErrorCode::InvalidConfig,
                "core.cmake.unavailablePreset",
                &[preset],
            ));
        }
        Ok(())
    }
}

/// Complete validated in-memory configuration for a project or standalone session.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectConfiguration {
    pub cmake: CMakeSettings,
    pub flash: FlashMethod,
    pub flash_options: FlashOptions,
    pub serial: SerialSettings,
}

impl ProjectConfiguration {
    pub fn validate(&self) -> Result<()> {
        if let Some(ref file) = self.cmake.toolchain_file
            && (!Self::is_relative(file) || self.cmake.configure_preset.is_some())
        {
            return Err(OchetosError::coded(
                ErrorCode::InvalidConfig,
                "core.project.invalidToolchainPath",
            ));
        }
        if let Some(ref preset) = self.cmake.configure_preset
            && (preset.is_empty() || preset.contains(['\n', '\r', '\0']))
        {
            return Err(OchetosError::coded(
                ErrorCode::InvalidConfig,
                "core.project.invalidPresetName",
            ));
        }
        if let Some(ref target) = self.cmake.target {
            let valid = !target.is_empty()
                && !target.starts_with('-')
                && target
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'+' | b'-'));
            if !valid {
                return Err(OchetosError::coded(
                    ErrorCode::InvalidConfig,
                    "core.project.invalidTargetName",
                ));
            }
        }
        self.flash_options.validate()?;
        self.serial.validate()?;
        Ok(())
    }

    /// Cross-platform check ensuring a path is strictly relative within a project directory.
    #[must_use]
    pub fn is_relative(path: &str) -> bool {
        if path.is_empty() || path.contains('\0') || path.starts_with('/') || path.starts_with('\\')
        {
            return false;
        }
        // Reject Windows drive prefixes (e.g. `C:foo` or `C:\foo`).
        let bytes = path.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            return false;
        }
        let mut saw_normal = false;
        for comp in Path::new(path).components() {
            match comp {
                Component::Prefix(_) | Component::RootDir | Component::ParentDir => return false,
                Component::Normal(seg) => {
                    if seg == ".." || seg.to_string_lossy().split(['/', '\\']).any(|s| s == "..") {
                        return false;
                    }
                    saw_normal = true;
                }
                Component::CurDir => {}
            }
        }
        saw_normal
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_project_configuration_invariants() {
        let valid = ProjectConfiguration::default();
        assert!(valid.validate().is_ok());

        let mut bad_toolchain = ProjectConfiguration::default();
        bad_toolchain.cmake.toolchain_file = Some("../outside.cmake".into());
        assert!(bad_toolchain.validate().is_err());

        bad_toolchain.cmake.toolchain_file = Some(r"C:\abs\toolchain.cmake".into());
        assert!(bad_toolchain.validate().is_err());

        bad_toolchain.cmake.toolchain_file = Some("cmake/arm.cmake".into());
        bad_toolchain.cmake.configure_preset = Some("Debug".into());
        assert!(bad_toolchain.validate().is_err());

        let mut bad_target = ProjectConfiguration::default();
        bad_target.cmake.target = Some("-rf".into());
        assert!(bad_target.validate().is_err());

        let mut bad_serial = ProjectConfiguration::default();
        bad_serial.serial.baud = 12345;
        assert!(bad_serial.validate().is_err());
    }
}
