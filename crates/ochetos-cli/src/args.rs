use clap::{Args, Parser, Subcommand, ValueEnum};
use ochetos_core::cli_support::SkillTarget;
use ochetos_core::firmware_image::FirmwareImage;
use ochetos_core::l10n::AppLanguage;
use ochetos_core::project::{CMakeBuildType, FlashMethod, FlashOptions, Parity, SwdConnectMode};
use ochetos_core::serial_traffic::{SerialFormat, SerialLineEnding};
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::time::Duration;

/// Unified headless CLI for Ochetos STM32 build, flash, serial monitoring, and `CubeCLI`.
#[derive(Parser, Debug)]
#[command(
    name = "ochetos",
    about = "Unified headless CLI for Ochetos STM32 build, flash, serial monitoring, and CubeCLI.",
    disable_version_flag = true
)]
pub struct Cli {
    #[command(flatten)]
    pub global: GlobalArgs,

    #[command(subcommand)]
    pub command: Option<Command>,
}

/// Global options accepted before or after any subcommand.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent clap global flags"
)]
#[derive(Args, Debug, Clone)]
pub struct GlobalArgs {
    /// Print version, executable path, and toolchain location.
    #[arg(short = 'V', long, global = true)]
    pub version: bool,

    /// Emit a single schema v1 JSON object on stdout.
    #[arg(long, global = true, conflicts_with = "jsonl")]
    pub json: bool,

    /// Emit schema v1 JSON lines (events + final result) on stdout.
    #[arg(long, global = true, conflicts_with = "json")]
    pub jsonl: bool,

    /// Suppress non-essential progress lines in human output mode.
    #[arg(short, long, global = true)]
    pub quiet: bool,

    /// Override default operation timeout in seconds.
    #[arg(long, global = true, value_name = "SECS")]
    pub timeout: Option<u64>,

    /// Display language for human-readable messages.
    #[arg(long, global = true, value_enum, default_value_t = LangArg::System)]
    pub lang: LangArg,

    /// Override Ochetos's managed toolchain directory.
    #[arg(long, global = true, value_name = "DIR")]
    pub toolchain_dir: Option<PathBuf>,

    /// Override Ochetos's isolated `CMake` build cache directory.
    #[arg(
        long,
        global = true,
        value_name = "DIR",
        help = "Override Ochetos's isolated CMake build cache directory."
    )]
    pub cache_dir: Option<PathBuf>,
}

#[derive(Copy, Clone, Debug, ValueEnum)]
pub enum LangArg {
    System,
    En,
    #[value(name = "zh-Hans", alias = "zh-hans", alias = "zh")]
    ZhHans,
}

impl LangArg {
    #[must_use]
    pub const fn to_app_language(self) -> AppLanguage {
        match self {
            Self::System => AppLanguage::System,
            Self::En => AppLanguage::English,
            Self::ZhHans => AppLanguage::ZhHans,
        }
    }
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Report version, toolchain readiness, connected devices, and optional project presets.
    Status {
        /// Optional project directory for reading configure presets without running `CMake`.
        #[arg(long, value_name = "DIR")]
        project: Option<PathBuf>,
        /// Device categories to include.
        #[arg(long, value_enum, default_value_t = DeviceKind::All)]
        kind: DeviceKind,
        /// Include full managed toolchain bundle entries.
        #[arg(long)]
        verbose: bool,
    },
    /// List connected serial ports, ST-LINK probes, and USB DFU devices.
    Devices {
        #[command(subcommand)]
        action: DevicesAction,
    },
    /// Inspect, install, or export Ochetos's managed `STM32CubeCLI` toolchains.
    #[command(about = "Inspect, install, or export Ochetos's managed STM32CubeCLI toolchains.")]
    Tools {
        #[command(subcommand)]
        action: ToolsAction,
    },
    /// Inspect, configure, build, and run STM32 `CMake` projects.
    #[command(about = "Inspect, configure, build, and run STM32 CMake projects.")]
    Project {
        #[command(subcommand)]
        action: ProjectAction,
    },
    /// Identify targets, program firmware, reset, erase, dump Flash, or read Option Bytes.
    Flash {
        #[command(subcommand)]
        action: FlashAction,
    },
    /// List, send to, or monitor host serial ports.
    Serial {
        #[command(subcommand)]
        action: SerialAction,
    },
    /// Pass arguments directly to the managed `STM32CubeCLI` executable.
    #[command(about = "Pass arguments directly to the managed STM32CubeCLI executable.")]
    Cube {
        #[arg(last = true, allow_hyphen_values = true, required = true)]
        args: Vec<String>,
    },
    /// Execute a command inside Ochetos's managed toolchain environment.
    Exec {
        #[arg(last = true, allow_hyphen_values = true, required = true)]
        args: Vec<String>,
    },
    /// Print the embedded Agent Skill or manage its bundled directory link.
    Skill {
        #[command(subcommand)]
        action: SkillAction,
    },
}

#[derive(Subcommand, Copy, Clone, Debug)]
pub enum DevicesAction {
    /// List discovered hardware devices.
    List {
        #[arg(long, value_enum, default_value_t = DeviceKind::All)]
        kind: DeviceKind,
    },
}

#[derive(Copy, Clone, Debug, ValueEnum, PartialEq, Eq)]
pub enum DeviceKind {
    All,
    Serial,
    Swd,
    Dfu,
}

#[derive(Subcommand, Copy, Clone, Debug)]
pub enum ToolsAction {
    /// Report installed `CubeCLI`, build bundles, programmer bundle, and any issues.
    Status {
        /// Include full bundle entries (version, platform, path).
        #[arg(long)]
        verbose: bool,
    },
    /// Download/verify `STM32CubeCLI` and install missing managed toolchain bundles.
    Install {
        /// Include full bundle entries (version, platform, path).
        #[arg(long)]
        verbose: bool,
    },
    /// Export environment variables (PATH and CUBE_*) for external scripts.
    Env {
        #[arg(long, value_enum, default_value_t = EnvFormat::Shell)]
        format: EnvFormat,
    },
}

#[derive(Copy, Clone, Debug, ValueEnum)]
pub enum EnvFormat {
    Shell,
    Powershell,
    Json,
}

#[derive(Subcommand, Debug)]
pub enum ProjectAction {
    /// List configure presets declared in the project without running `CMake`.
    Presets {
        #[arg(long, value_name = "DIR")]
        project: Option<PathBuf>,
    },
    /// Inspect `CMake` presets and executable targets using cached configuration when available.
    Inspect {
        #[command(flatten)]
        build: ProjectBuildArgs,
    },
    /// Configure `CMake` in Ochetos's isolated build cache.
    Configure {
        #[command(flatten)]
        build: ProjectBuildArgs,
        #[arg(long)]
        fresh: bool,
    },
    /// Build an executable firmware target in Ochetos's isolated build cache.
    Build {
        #[command(flatten)]
        build: ProjectBuildArgs,
        #[arg(long)]
        target: Option<String>,
        #[arg(long)]
        fresh: bool,
    },
    /// Build and flash a firmware target onto the selected STM32 hardware.
    Run {
        #[command(flatten)]
        build: ProjectBuildArgs,
        #[arg(long)]
        target: Option<String>,
        #[arg(long)]
        fresh: bool,
        #[command(flatten)]
        hw: Box<TargetArgs>,
        #[command(flatten)]
        confirm: ConfirmArgs,
        #[command(flatten)]
        monitor: Box<MonitorAfterFlashArgs>,
    },
}

#[derive(Args, Debug, Clone)]
pub struct ProjectBuildArgs {
    /// Project directory (defaults to current working directory).
    #[arg(long, value_name = "DIR")]
    pub project: Option<PathBuf>,
    /// `CMake` configure preset name.
    #[arg(long)]
    pub preset: Option<String>,
    /// Project-relative `CMake` toolchain file path (mutually exclusive with --preset).
    #[arg(long, value_name = "REL_PATH")]
    pub toolchain_file: Option<String>,
    /// `CMake` build type used with --toolchain-file.
    #[arg(long, value_enum, default_value_t = BuildTypeArg::Debug)]
    pub build_type: BuildTypeArg,
}

#[derive(Copy, Clone, Debug, ValueEnum)]
pub enum BuildTypeArg {
    Debug,
    Release,
    #[value(name = "RelWithDebInfo", alias = "relwithdebinfo")]
    RelWithDebInfo,
    #[value(name = "MinSizeRel", alias = "minsizerel")]
    MinSizeRel,
}

impl BuildTypeArg {
    #[must_use]
    pub const fn to_cmake(self) -> CMakeBuildType {
        match self {
            Self::Debug => CMakeBuildType::Debug,
            Self::Release => CMakeBuildType::Release,
            Self::RelWithDebInfo => CMakeBuildType::RelWithDebInfo,
            Self::MinSizeRel => CMakeBuildType::MinSizeRel,
        }
    }
}

#[derive(Subcommand, Debug)]
pub enum FlashAction {
    /// Read target chip metadata without writing Flash.
    Identify {
        #[command(flatten)]
        hw: TargetArgs,
    },
    /// Program and verify an ELF, AXF, OUT, HEX, or BIN image.
    Write {
        #[arg(long, value_name = "PATH")]
        file: PathBuf,
        /// Explicit 32-bit hex load address (required for raw .bin files).
        #[arg(long, value_name = "HEX_ADDR", value_parser = parse_hex_addr)]
        addr: Option<u64>,
        #[command(flatten)]
        hw: Box<TargetArgs>,
        #[command(flatten)]
        confirm: ConfirmArgs,
        #[command(flatten)]
        monitor: Box<MonitorAfterFlashArgs>,
    },
    /// Perform a hardware/system reset over SWD.
    Reset {
        #[command(flatten)]
        hw: TargetArgs,
    },
    /// Mass-erase internal Flash after identifying and confirming the target.
    Erase {
        #[command(flatten)]
        hw: TargetArgs,
        #[command(flatten)]
        confirm: ConfirmArgs,
    },
    /// Dump the target's full internal Flash to a .bin or .hex file.
    Dump {
        #[arg(long, value_name = "PATH")]
        output: PathBuf,
        #[command(flatten)]
        hw: TargetArgs,
    },
    /// Read and parse target Option Bytes including RDP status.
    OptionBytes {
        #[command(flatten)]
        hw: TargetArgs,
        /// Return only RDP level and raw RDP value without individual entries.
        #[arg(long, conflicts_with = "verbose")]
        rdp_only: bool,
        /// Include verbose per-entry descriptions from `STM32_Programmer_CLI`.
        #[arg(long, conflicts_with = "rdp_only")]
        verbose: bool,
    },
}

#[derive(Args, Debug, Clone)]
pub struct TargetArgs {
    #[arg(long, value_enum)]
    pub method: Option<FlashMethodArg>,
    #[arg(long, value_name = "SN")]
    pub probe_sn: Option<String>,
    #[arg(long, value_name = "SN")]
    pub dfu_sn: Option<String>,
    #[arg(long, value_name = "PORT")]
    pub port: Option<String>,
    #[arg(long, value_name = "SN")]
    pub usb_sn: Option<String>,
    #[arg(long, value_enum, default_value_t = SwdModeArg::Normal)]
    pub swd_mode: SwdModeArg,
    #[arg(long, value_name = "KHZ")]
    pub swd_freq_khz: Option<u32>,
    #[arg(long, default_value_t = FlashOptions::default().uart_baud_rate, value_name = "BAUD")]
    pub uart_baud: u32,
}

// Build-only commands and serial reset create target arguments without going through clap.
impl Default for TargetArgs {
    fn default() -> Self {
        Self {
            method: None,
            probe_sn: None,
            dfu_sn: None,
            port: None,
            usb_sn: None,
            swd_mode: SwdModeArg::Normal,
            swd_freq_khz: None,
            uart_baud: FlashOptions::default().uart_baud_rate,
        }
    }
}

#[derive(Copy, Clone, Debug, ValueEnum)]
pub enum FlashMethodArg {
    Uart,
    Swd,
    Dfu,
}

impl FlashMethodArg {
    #[must_use]
    pub const fn to_core(self) -> FlashMethod {
        match self {
            Self::Uart => FlashMethod::Uart,
            Self::Swd => FlashMethod::Swd,
            Self::Dfu => FlashMethod::Dfu,
        }
    }
}

#[derive(Copy, Clone, Debug, Default, ValueEnum)]
pub enum SwdModeArg {
    #[default]
    Normal,
    #[value(name = "under-reset")]
    UnderReset,
}

impl SwdModeArg {
    #[must_use]
    pub const fn to_core(self) -> SwdConnectMode {
        match self {
            Self::Normal => SwdConnectMode::Normal,
            Self::UnderReset => SwdConnectMode::UnderReset,
        }
    }
}

#[derive(Args, Debug, Clone, Default)]
pub struct MonitorAfterFlashArgs {
    /// Capture serial output after flashing for this duration (e.g. 500ms, 3s).
    #[arg(id = "monitor_duration", long = "monitor-duration", value_name = "DUR", value_parser = parse_duration, group = "monitor_stop")]
    pub duration: Option<Duration>,
    /// Capture serial output after flashing until this substring appears.
    #[arg(
        id = "monitor_until",
        long = "monitor-until",
        value_name = "TEXT",
        value_parser = clap::builder::NonEmptyStringValueParser::new(),
        group = "monitor_stop"
    )]
    pub until: Option<String>,
    /// Serial port for post-flash monitoring (defaults to the unique USB serial port).
    #[arg(
        id = "monitor_port",
        long = "monitor-port",
        value_name = "PORT",
        requires = "monitor_stop"
    )]
    pub port: Option<String>,
    /// Baud rate for post-flash serial monitoring (defaults to 115200).
    #[arg(
        id = "monitor_baud",
        long = "monitor-baud",
        value_name = "BAUD",
        requires = "monitor_stop"
    )]
    pub baud: Option<u32>,
}

#[derive(Args, Debug, Clone, Default)]
pub struct ConfirmArgs {
    /// Expected STM32 device ID (e.g. 0x410). Confirms destructive operation when matched.
    #[arg(long, value_name = "HEX_ID", value_parser = parse_chip_id)]
    pub expect_chip_id: Option<u16>,
    /// Expected internal Flash capacity in KiB.
    #[arg(long, value_name = "KIB")]
    pub expect_flash_kib: Option<usize>,
    /// Expected ST-LINK probe serial number.
    #[arg(long, value_name = "SN")]
    pub expect_probe_sn: Option<String>,
    /// Explicitly confirm the identified target without interactive prompting.
    #[arg(short, long)]
    pub yes: bool,
}

#[derive(Subcommand, Debug)]
pub enum SerialAction {
    /// List available serial ports.
    List,
    /// Open a serial port, send one payload, and close immediately.
    Send {
        #[command(flatten)]
        port: SerialPortArgs,
        #[command(flatten)]
        config: SerialConfigArgs,
        #[command(flatten)]
        payload: SerialSendPayloadArgs,
        #[arg(long, value_enum, default_value_t = LineEndingArg::None)]
        line_ending: LineEndingArg,
    },
    /// Monitor a serial port with non-interactive stop conditions or interactive TTY mode.
    Monitor {
        #[command(flatten)]
        port: SerialPortArgs,
        #[command(flatten)]
        config: SerialConfigArgs,
        #[arg(long, value_enum, default_value_t = SerialFormatArg::Text)]
        format: SerialFormatArg,
        #[arg(long)]
        timestamp: bool,
        #[arg(long, conflicts_with_all = ["send_hex", "send_file"])]
        send: Option<String>,
        #[arg(long, conflicts_with_all = ["send", "send_file"])]
        send_hex: Option<String>,
        #[arg(long, value_name = "PATH", conflicts_with_all = ["send", "send_hex"])]
        send_file: Option<PathBuf>,
        #[arg(long, value_enum, default_value_t = LineEndingArg::None)]
        line_ending: LineEndingArg,
        /// Stop after this duration (e.g. 500ms, 5s, 2m).
        #[arg(long, value_parser = parse_duration)]
        duration: Option<Duration>,
        /// Stop after receiving this many newline-terminated lines.
        #[arg(long)]
        lines: Option<NonZeroUsize>,
        /// Stop after receiving this many raw bytes.
        #[arg(long)]
        bytes: Option<NonZeroUsize>,
        /// Stop once this substring appears in the decoded text stream.
        #[arg(long, conflicts_with = "until_regex", value_parser = clap::builder::NonEmptyStringValueParser::new())]
        until: Option<String>,
        /// Stop once this regular expression matches the decoded text stream.
        #[arg(long, conflicts_with = "until", value_parser = clap::builder::NonEmptyStringValueParser::new())]
        until_regex: Option<String>,
        /// Maximum bytes included in `--json` `output` (defaults to 65536).
        #[arg(long, value_name = "BYTES")]
        max_bytes: Option<NonZeroUsize>,
        /// Trigger an SWD reset immediately after opening the serial port to capture boot logs.
        #[arg(long)]
        reset: bool,
        /// ST-LINK probe serial number used with --reset.
        #[arg(long, value_name = "SN", requires = "reset")]
        probe_sn: Option<String>,
        /// SWD connect mode used with --reset.
        #[arg(long, value_enum, requires = "reset")]
        swd_mode: Option<SwdModeArg>,
        /// SWD clock frequency in kHz used with --reset.
        #[arg(long, value_name = "KHZ", requires = "reset")]
        swd_freq_khz: Option<u32>,
        /// Bridge stdin/stdout interactively (requires a TTY).
        #[arg(long)]
        interactive: bool,
    },
}

#[derive(Args, Debug, Clone)]
pub struct SerialPortArgs {
    #[arg(long, value_name = "PORT")]
    pub port: Option<String>,
    #[arg(long, value_name = "SN")]
    pub usb_sn: Option<String>,
}

#[derive(Args, Debug, Clone)]
pub struct SerialConfigArgs {
    #[arg(long, default_value_t = 115_200)]
    pub baud: u32,
    #[arg(long, value_enum, default_value_t = ParityArg::None)]
    pub parity: ParityArg,
    #[arg(long, default_value_t = 1)]
    pub stop_bits: u8,
}

#[derive(Args, Debug, Clone)]
#[group(required = true, multiple = false)]
pub struct SerialSendPayloadArgs {
    #[arg(long)]
    pub text: Option<String>,
    #[arg(long)]
    pub hex: Option<String>,
    #[arg(long, value_name = "PATH")]
    pub file: Option<PathBuf>,
}

#[derive(Copy, Clone, Debug, ValueEnum)]
pub enum ParityArg {
    None,
    Even,
    Odd,
}

impl ParityArg {
    #[must_use]
    pub const fn to_core(self) -> Parity {
        match self {
            Self::None => Parity::None,
            Self::Even => Parity::Even,
            Self::Odd => Parity::Odd,
        }
    }
}

#[derive(Copy, Clone, Debug, ValueEnum)]
pub enum SerialFormatArg {
    Text,
    Hex,
}

impl SerialFormatArg {
    #[must_use]
    pub const fn to_core(self) -> SerialFormat {
        match self {
            Self::Text => SerialFormat::Text,
            Self::Hex => SerialFormat::Hex,
        }
    }
}

#[derive(Copy, Clone, Debug, ValueEnum)]
pub enum LineEndingArg {
    None,
    Lf,
    Cr,
    Crlf,
}

impl LineEndingArg {
    #[must_use]
    pub const fn to_core(self) -> SerialLineEnding {
        match self {
            Self::None => SerialLineEnding::None,
            Self::Lf => SerialLineEnding::Lf,
            Self::Cr => SerialLineEnding::Cr,
            Self::Crlf => SerialLineEnding::CrLf,
        }
    }
}

#[derive(Subcommand, Debug)]
pub enum SkillAction {
    /// Print the default target path for an Agent Skill installation.
    Path {
        #[arg(long, value_enum, default_value_t = SkillTargetArg::Agents)]
        target: SkillTargetArg,
    },
    /// Print the embedded SKILL.md or CLI contract reference to stdout.
    Print {
        #[arg(long, value_enum, default_value_t = SkillFile::Skill)]
        file: SkillFile,
    },
    /// Link the bundled Agent Skill into a standard directory or custom path.
    Install {
        #[arg(long, value_enum, default_value_t = SkillTargetArg::Agents)]
        target: SkillTargetArg,
        #[arg(long, value_name = "DIR")]
        dir: Option<PathBuf>,
        /// Replace an existing conflicting or dangling link without deleting its target.
        #[arg(long)]
        force: bool,
    },
    /// Remove the Agent Skill link from a standard directory or custom path.
    Uninstall {
        #[arg(long, value_enum, default_value_t = SkillTargetArg::Agents)]
        target: SkillTargetArg,
        #[arg(long, value_name = "DIR")]
        dir: Option<PathBuf>,
        /// Also remove a conflicting or dangling directory link.
        #[arg(long, conflicts_with = "if_matches_bundled")]
        force: bool,
        #[arg(long, hide = true)]
        if_matches_bundled: bool,
    },
}

#[derive(Copy, Clone, Debug, ValueEnum)]
pub enum SkillTargetArg {
    Agents,
    Claude,
    Codex,
}

impl SkillTargetArg {
    #[must_use]
    pub const fn to_core(self) -> SkillTarget {
        match self {
            Self::Agents => SkillTarget::Agents,
            Self::Claude => SkillTarget::Claude,
            Self::Codex => SkillTarget::Codex,
        }
    }
}

#[derive(Copy, Clone, Debug, ValueEnum)]
pub enum SkillFile {
    Skill,
    Contract,
}

/// Parses a `0x`-prefixed 32-bit hexadecimal load address.
pub fn parse_hex_addr(raw: &str) -> Result<u64, String> {
    FirmwareImage::parse_load_address(raw)
        .ok_or_else(|| ochetos_core::l10n::tr_args("cli.invalidAddress", &[raw]))
}

/// Parses a `0x`-prefixed 16-bit STM32 device ID (for example `0x410`).
pub fn parse_chip_id(raw: &str) -> Result<u16, String> {
    let trimmed = raw.trim();
    let hex = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .ok_or_else(|| ochetos_core::l10n::tr_args("cli.invalidChipId", &[raw]))?;
    if hex.is_empty() || hex.len() > 4 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ochetos_core::l10n::tr_args("cli.invalidChipId", &[raw]));
    }
    u16::from_str_radix(hex, 16)
        .ok()
        .filter(|&id| id > 0)
        .ok_or_else(|| ochetos_core::l10n::tr_args("cli.invalidChipId", &[raw]))
}

/// Parses a positive duration string (`500ms`, `5s`, `2m`, or bare seconds).
pub fn parse_duration(raw: &str) -> Result<Duration, String> {
    let trimmed = raw.trim();
    let (num, unit) = ["ms", "s", "m"]
        .into_iter()
        .find_map(|suffix| trimmed.strip_suffix(suffix).map(|v| (v, suffix)))
        .unwrap_or((trimmed, "s"));
    let value: u64 = num
        .trim()
        .parse()
        .map_err(|_| ochetos_core::l10n::tr_args("cli.invalidDuration", &[raw]))?;
    if value == 0 {
        return Err(ochetos_core::l10n::tr_args("cli.invalidDuration", &[raw]));
    }
    let millis = match unit {
        "ms" => Some(value),
        "s" => value.checked_mul(1000),
        "m" => value.checked_mul(60_000),
        _ => None,
    };
    millis
        .map(Duration::from_millis)
        .ok_or_else(|| ochetos_core::l10n::tr_args("cli.invalidDuration", &[raw]))
}
