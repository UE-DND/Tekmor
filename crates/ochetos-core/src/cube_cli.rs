use crate::command_runner::{CancelToken, CommandRunner, ToolLog};
use crate::cube_installation::atomic_write_bytes;
use crate::error::{
    CommandResult, ErrorCode, FlashProgress, OchetosError, ResetState, Result, WriteState,
    ok_if_found, programming_deadline,
};
use crate::firmware_image::FirmwareImage;
use crate::hardware::{DFUDevice, DeviceDiscovery, STLinkProbe, SerialDevice};
use crate::l10n;
use crate::project::{FlashMethod, FlashOptions, SwdConnectMode};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;
use uuid::Uuid;

/// Wraps `STM32CubeCLI` execution and isolated bundle/cache/log environment variables.
#[derive(Clone, Debug)]
pub struct CubeCLI {
    pub executable: PathBuf,
    pub directory: Option<PathBuf>,
    pub(crate) process_environment: HashMap<String, String>,
    runner: CommandRunner,
}

impl CubeCLI {
    #[must_use]
    pub fn new(executable: PathBuf, directory: Option<PathBuf>) -> Self {
        let base: HashMap<String, String> = std::env::vars().collect();
        Self::with_env(executable, directory, base, CommandRunner::new())
    }

    pub fn with_env(
        executable: PathBuf,
        directory: Option<PathBuf>,
        mut environment: HashMap<String, String>,
        runner: CommandRunner,
    ) -> Self {
        let mut extra_paths: Vec<PathBuf> = executable
            .parent()
            .into_iter()
            .map(Path::to_path_buf)
            .collect();
        #[cfg(target_os = "macos")]
        extra_paths.extend(
            ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"]
                .into_iter()
                .map(PathBuf::from),
        );
        // Windows stores the inherited variable as Path on many machines.
        // Avoid two case variants racing when Command builds its environment.
        #[cfg(target_os = "windows")]
        if let Some(key) = environment
            .keys()
            .find(|k| k.eq_ignore_ascii_case("PATH") && k.as_str() != "PATH")
            .cloned()
            && let Some(value) = environment.remove(&key)
        {
            environment.entry("PATH".into()).or_insert(value);
        }
        if let Some(existing) = environment.get("PATH") {
            extra_paths.extend(std::env::split_paths(existing));
        }
        if let Ok(joined) = std::env::join_paths(&extra_paths) {
            environment.insert("PATH".into(), joined.to_string_lossy().into_owned());
        }
        environment.insert("LC_ALL".into(), "en_US.UTF-8".into());

        if let Some(ref dir) = directory {
            for (key, sub) in [
                ("CUBE_BUNDLE_PATH", "bundles"),
                ("CUBE_CACHE_PATH", "cache"),
                ("CUBE_LOG_PATH", "logs"),
            ] {
                environment.insert(key.into(), dir.join(sub).to_string_lossy().into_owned());
            }
            environment.remove("CUBE_BUNDLE_PATH_EXTRA");
        }

        Self {
            executable,
            directory,
            process_environment: environment,
            runner,
        }
    }

    #[must_use]
    pub const fn process_environment(&self) -> &HashMap<String, String> {
        &self.process_environment
    }

    #[must_use]
    pub fn setting_environment(&self, additions: HashMap<String, String>) -> Self {
        let mut next = self.clone();
        next.process_environment.extend(additions);
        next
    }

    fn working_dir<'a>(&'a self, directory: Option<&'a Path>) -> Option<&'a Path> {
        let fallback_dir = self
            .directory
            .as_deref()
            .filter(|d| d.exists())
            .or_else(|| self.executable.parent());
        directory.or(fallback_dir)
    }

    pub fn run(
        &self,
        arguments: &[&str],
        directory: Option<&Path>,
        timeout: Option<Duration>,
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<CommandResult> {
        self.run_split(arguments, directory, timeout, cancel, log, log)
    }

    /// Runs `CubeCLI` with separate streaming callbacks for `stdout` and `stderr`.
    pub fn run_split(
        &self,
        arguments: &[&str],
        directory: Option<&Path>,
        timeout: Option<Duration>,
        cancel: &CancelToken,
        stdout_log: &ToolLog,
        stderr_log: &ToolLog,
    ) -> Result<CommandResult> {
        self.runner.run_split(
            &self.executable,
            arguments,
            self.working_dir(directory),
            Some(&self.process_environment),
            timeout,
            cancel,
            stdout_log,
            stderr_log,
        )
    }

    pub fn version(&self, cancel: &CancelToken, log: &ToolLog) -> Result<String> {
        let result = self.run(
            &["--version"],
            None,
            Some(Duration::from_secs(10)),
            cancel,
            log,
        )?;
        result.require_success(&l10n::tr("core.cube.opCheck"))?;
        result
            .output
            .lines()
            .next()
            .map(str::to_string)
            .ok_or_else(|| OchetosError::tr("core.cube.missingVersion"))
    }

    pub fn resolve(&self, command: &str, cancel: &CancelToken, log: &ToolLog) -> Result<Vec<u8>> {
        let result = self.run(
            &["--json", "--resolve", command],
            None,
            Some(Duration::from_secs(10)),
            cancel,
            log,
        )?;
        result.require_success(&l10n::tr_args("core.cube.opResolveCommand", &[command]))?;
        let data = result.output.into_bytes();
        serde_json::from_slice::<serde_json::Value>(&data)
            .map_err(|_| OchetosError::tr_args("core.cube.invalidCommandInfo", &[command]))?;
        Ok(data)
    }
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct ResolvedCommand {
    pub command: Vec<String>,
    pub bundle: Option<ResolvedOwner>,
    pub exported: Option<HashMap<String, String>>,
}

impl ResolvedCommand {
    pub(crate) fn executable(&self) -> Option<&Path> {
        self.command
            .first()
            .map(Path::new)
            .filter(|p| p.is_absolute())
    }
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct ResolvedOwner {
    pub name: String,
    pub version: String,
}

/// Parsed STM32 target metadata reported by `STM32_Programmer_CLI`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChipInformation {
    pub id: u16,
    pub name: Option<String>,
    pub flash_bytes: Option<usize>,
    pub revision: Option<String>,
    pub bootloader: Option<String>,
    pub voltage: Option<String>,
    pub probe_serial_number: Option<String>,
}

impl ChipInformation {
    #[must_use]
    pub fn title(&self) -> &str {
        self.name.as_deref().unwrap_or("STM32")
    }

    #[must_use]
    pub fn id_label(&self) -> String {
        format!("0x{:03X}", self.id)
    }

    #[must_use]
    pub fn details(&self) -> String {
        [
            Some(self.id_label()),
            self.flash_bytes.map(|f| format!("{} KiB Flash", f / 1024)),
            self.revision.clone(),
            self.bootloader
                .as_ref()
                .map(|bl| format!("Bootloader {bl}")),
            self.voltage.clone(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
    }

    #[must_use]
    pub fn same_target(&self, previous: &Self) -> bool {
        self.id == previous.id
            && self.name == previous.name
            && self.flash_bytes == previous.flash_bytes
            && self.revision == previous.revision
            && self.bootloader == previous.bootloader
            && self.probe_serial_number == previous.probe_serial_number
    }

    #[must_use]
    pub fn plain_text(output: &str) -> String {
        // Strip ANSI CSI sequences before field parsing.
        let mut out = String::with_capacity(output.len());
        let bytes = output.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == 0x1B && bytes.get(i + 1) == Some(&b'[') {
                i += 2;
                while i < bytes.len() && !(0x40..=0x7E).contains(&bytes[i]) {
                    i += 1;
                }
                if i < bytes.len() {
                    i += 1;
                }
            } else {
                let Some(ch) = output[i..].chars().next() else {
                    break;
                };
                out.push(ch);
                i += ch.len_utf8();
            }
        }
        out
    }

    pub fn parse_programmer(output: &str) -> Result<Self> {
        let mut fields: HashMap<String, String> = HashMap::new();
        for line in Self::plain_text(output).lines() {
            let Some((left, right)) = line.split_once(':') else {
                continue;
            };
            fields.insert(left.trim().to_ascii_lowercase(), right.trim().to_string());
        }

        let raw_id = fields
            .get("device id")
            .or_else(|| fields.get("chip id"))
            .and_then(|s| s.split_whitespace().next())
            .unwrap_or("");
        let id = parse_hex_prefixed(raw_id)
            .and_then(|v| u16::try_from(v).ok())
            .filter(|&v| v > 0)
            .ok_or_else(|| OchetosError::tr("core.cube.programmerInvalidChipID"))?;

        let value = |key: &str| {
            fields
                .get(key)
                .filter(|v| !matches!(v.as_str(), "" | "--" | "N/A"))
                .cloned()
        };

        if let Some(dev_type) = value("device type")
            && !dev_type.eq_ignore_ascii_case("MCU")
        {
            return Err(OchetosError::tr_args(
                "core.cube.unsupportedDeviceType",
                &[&dev_type],
            ));
        }

        let flash_bytes = value("flash size")
            .or_else(|| value("nvm size"))
            .and_then(|s| Self::parse_capacity(&s));
        let bootloader = value("bl version")
            .or_else(|| value("bootloader version"))
            .or_else(|| value("bootloader protocol version"));
        let probe_serial_number = value("st-link sn").filter(|sn| {
            !sn.is_empty()
                && sn
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        });

        Ok(Self {
            id,
            name: value("device name"),
            flash_bytes,
            revision: value("revision id"),
            bootloader,
            voltage: value("voltage"),
            probe_serial_number,
        })
    }

    #[must_use]
    pub fn parse_capacity(text: &str) -> Option<usize> {
        let compact: String = text
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_ascii_lowercase();
        let num_end = compact
            .bytes()
            .take_while(|b| b.is_ascii_digit() || *b == b'.')
            .count();
        if num_end == 0 {
            return None;
        }
        let val: f64 = compact[..num_end].parse().ok()?;
        if !val.is_finite() || val <= 0.0 {
            return None;
        }
        let multiplier = match &compact[num_end..] {
            "b" | "byte" | "bytes" => 1.0,
            "kb" | "kib" | "kbyte" | "kbytes" => 1024.0,
            "mb" | "mib" | "mbyte" | "mbytes" => f64::from(1024 * 1024),
            _ => return None,
        };
        let bytes = val * multiplier;
        if bytes <= f64::from(64 * 1024 * 1024) && bytes.fract() == 0.0 {
            Some(bytes as usize)
        } else {
            None
        }
    }
}

/// One parsed STM32 Option Byte field returned by `STM32_Programmer_CLI -ob displ`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OptionByteEntry {
    pub name: String,
    pub value: String,
    pub description: Option<String>,
}

/// Decoded STM32 Read Out Protection (RDP) level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RdpLevel {
    Level0,
    LevelHalf,
    Level1,
    Level2,
    Unknown,
}

/// Parsed Option Bytes summary including RDP protection status.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OptionBytesInfo {
    pub entries: Vec<OptionByteEntry>,
    pub rdp_value: Option<String>,
    pub rdp_level: RdpLevel,
    pub raw_output: String,
}

impl OptionBytesInfo {
    #[must_use]
    pub const fn is_read_protected(&self) -> bool {
        matches!(self.rdp_level, RdpLevel::Level1 | RdpLevel::Level2)
    }

    #[must_use]
    pub fn parse(output: &str) -> Self {
        let plain = ChipInformation::plain_text(output);
        let mut entries = Vec::new();
        let mut seen = HashSet::new();
        let mut in_option_bytes = false;

        for raw_line in plain.lines() {
            let line = raw_line.trim();
            if line.to_ascii_uppercase().contains("OPTION BYTES") {
                in_option_bytes = true;
                continue;
            }
            let Some((left, right)) = line.split_once(':') else {
                continue;
            };
            let key = left.trim();
            let rest = right.trim();
            let valid_key = !key.is_empty()
                && key.as_bytes()[0].is_ascii_alphabetic()
                && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
            if !valid_key || rest.is_empty() {
                continue;
            }
            if !in_option_bytes && !rest.to_ascii_lowercase().starts_with("0x") {
                continue;
            }

            let (value_token, description) = if let (Some(open), Some(close)) =
                (rest.find('('), rest.rfind(')'))
                && open < close
            {
                let val = rest[..open].trim();
                let note = rest[open + 1..close].trim();
                (
                    val.to_string(),
                    (!note.is_empty()).then(|| note.to_string()),
                )
            } else {
                (rest.to_string(), None)
            };

            if value_token.is_empty() || !seen.insert(key.to_string()) {
                continue;
            }
            entries.push(OptionByteEntry {
                name: key.to_string(),
                value: value_token,
                description,
            });
        }

        let rdp = entries.iter().find(|e| e.name.eq_ignore_ascii_case("RDP"));
        let rdp_value = rdp.map(|e| e.value.clone());
        let rdp_level = rdp.map_or(RdpLevel::Unknown, Self::decode_rdp);
        Self {
            entries,
            rdp_value,
            rdp_level,
            raw_output: plain,
        }
    }

    fn decode_rdp(entry: &OptionByteEntry) -> RdpLevel {
        let lower = entry.value.to_ascii_lowercase();
        let Ok(byte) = u8::from_str_radix(lower.trim_prefix("0x"), 16) else {
            return RdpLevel::Unknown;
        };
        if let Some(level) = entry.description.as_deref().and_then(Self::extract_level) {
            return level;
        }
        match byte {
            0xAA => RdpLevel::Level0,
            0xBB => RdpLevel::Level1,
            0xCC => RdpLevel::Level2,
            _ => RdpLevel::Unknown,
        }
    }

    fn extract_level(desc: &str) -> Option<RdpLevel> {
        let lower = desc.to_ascii_lowercase();
        let trimmed = lower[lower.find("level")? + 5..].trim_start();
        [
            ("0.5", RdpLevel::LevelHalf),
            ("0", RdpLevel::Level0),
            ("1", RdpLevel::Level1),
            ("2", RdpLevel::Level2),
        ]
        .into_iter()
        .find_map(|(tok, level)| {
            trimmed
                .strip_prefix(tok)
                .filter(|rem| !rem.starts_with(|c: char| c.is_ascii_digit() || c == '.'))
                .map(|_| level)
        })
    }
}

/// Active physical connection to an STM32 target.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ChipConnection {
    Uart(SerialDevice),
    Swd(STLinkProbe),
    Dfu(DFUDevice),
}

impl ChipConnection {
    #[must_use]
    pub const fn flash_method(&self) -> FlashMethod {
        match self {
            Self::Uart(_) => FlashMethod::Uart,
            Self::Swd(_) => FlashMethod::Swd,
            Self::Dfu(_) => FlashMethod::Dfu,
        }
    }

    #[must_use]
    pub const fn id(&self) -> u64 {
        match self {
            Self::Uart(dev) => dev.registry_id,
            Self::Swd(probe) => probe.id,
            Self::Dfu(dev) => dev.id,
        }
    }

    pub fn present(&self) -> Result<bool> {
        Ok(match self {
            Self::Uart(dev) => DeviceDiscovery::serial()?.contains(dev),
            Self::Swd(probe) => DeviceDiscovery::probes()?.contains(probe),
            Self::Dfu(dev) => DeviceDiscovery::dfu_devices()?.contains(dev),
        })
    }

    pub fn arguments(
        &self,
        probes: &[STLinkProbe],
        dfu_devices: &[DFUDevice],
        confirmed_serial: Option<&str>,
        reuse_uart: bool,
        programming: bool,
        options: &FlashOptions,
    ) -> Result<Vec<String>> {
        match self {
            Self::Uart(device) => {
                let port_arg = Self::format_uart_port(&device.id);
                let mut args = vec![
                    "-c".into(),
                    format!("port={port_arg}"),
                    format!("br={}", options.uart_baud_rate),
                ];
                if reuse_uart {
                    args.push("noinit=1".into());
                }
                Ok(args)
            }
            Self::Swd(probe) => {
                let mode = if options.swd_mode == SwdConnectMode::UnderReset {
                    "UR"
                } else if programming {
                    "NORMAL"
                } else {
                    "HOTPLUG"
                };
                let mut args = vec!["-c".into(), "port=SWD".into(), format!("mode={mode}")];
                if let Some(freq) = options.swd_frequency_khz {
                    args.push(format!("freq={freq}"));
                }
                Self::usb_serial_arguments(
                    args,
                    probe,
                    probe.serial_number.as_deref(),
                    probes,
                    |p| p.serial_number.as_deref(),
                    confirmed_serial,
                    "core.cube.ambiguousProbe",
                )
            }
            Self::Dfu(device) => Self::usb_serial_arguments(
                vec!["-c".into(), "port=USB1".into()],
                device,
                device.serial_number.as_deref(),
                dfu_devices,
                |d| d.serial_number.as_deref(),
                confirmed_serial,
                "core.cube.ambiguousDFU",
            ),
        }
    }

    /// Formats UART port argument for `STM32_Programmer_CLI`, adding `\\.\` for Windows `COM10+`.
    #[must_use]
    pub fn format_uart_port(port_id: &str) -> String {
        #[cfg(target_os = "windows")]
        {
            if !port_id.starts_with(r"\\.\") {
                let upper = port_id.to_ascii_uppercase();
                if let Some(num) = upper
                    .strip_prefix("COM")
                    .and_then(|s| s.parse::<u32>().ok())
                    && num >= 10
                {
                    return format!(r"\\.\{port_id}");
                }
            }
        }
        port_id.to_string()
    }

    fn usb_serial_arguments<T: PartialEq>(
        mut base: Vec<String>,
        selected: &T,
        serial: Option<&str>,
        devices: &[T],
        serial_of: impl Fn(&T) -> Option<&str>,
        confirmed_serial: Option<&str>,
        ambiguous_key: &str,
    ) -> Result<Vec<String>> {
        if let Some(confirmed) = confirmed_serial {
            base.push(format!("sn={confirmed}"));
            return Ok(base);
        }
        if let Some(sn) = serial
            && devices.iter().filter(|d| serial_of(d) == Some(sn)).count() == 1
        {
            base.push(format!("sn={sn}"));
            return Ok(base);
        }
        if devices.len() == 1 && &devices[0] == selected {
            return Ok(base);
        }
        Err(OchetosError::coded(
            ErrorCode::DeviceAmbiguous,
            ambiguous_key,
        ))
    }
}

#[derive(Clone, Copy)]
enum ReadMode<'a> {
    Default,
    SyncedRetry,
    Confirmed(Option<&'a str>),
}

#[derive(Clone, Copy, Default)]
struct ExecFlags<'a> {
    confirmed_serial: Option<&'a str>,
    reuse_uart: bool,
    programming: bool,
    allow_disconnect: bool,
    timeout: Option<Duration>,
}

type PresenceCheck = Box<dyn Fn(&ChipConnection) -> Result<bool> + Send + Sync>;

/// High-level `STM32_Programmer_CLI` operations driven through [`CubeCLI`].
pub struct CubeProgrammer {
    cli: CubeCLI,
    is_present: PresenceCheck,
    probes: Box<dyn Fn() -> Result<Vec<STLinkProbe>> + Send + Sync>,
    dfu_devices: Box<dyn Fn() -> Result<Vec<DFUDevice>> + Send + Sync>,
    deadline: Box<dyn Fn(FlashMethod, usize) -> Duration + Send + Sync>,
    reset_deadline: Duration,
}

impl CubeProgrammer {
    #[must_use]
    pub fn new(cli: CubeCLI) -> Self {
        Self::with_hooks(
            cli,
            Box::new(ChipConnection::present),
            Box::new(DeviceDiscovery::probes),
            Box::new(DeviceDiscovery::dfu_devices),
            Box::new(programming_deadline),
            Duration::from_secs(12),
        )
    }

    #[must_use]
    pub fn with_hooks(
        cli: CubeCLI,
        is_present: PresenceCheck,
        probes: Box<dyn Fn() -> Result<Vec<STLinkProbe>> + Send + Sync>,
        dfu_devices: Box<dyn Fn() -> Result<Vec<DFUDevice>> + Send + Sync>,
        deadline: Box<dyn Fn(FlashMethod, usize) -> Duration + Send + Sync>,
        reset_deadline: Duration,
    ) -> Self {
        Self {
            cli,
            is_present,
            probes,
            dfu_devices,
            deadline,
            reset_deadline,
        }
    }

    pub fn read(
        &self,
        connection: &ChipConnection,
        options: &FlashOptions,
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<ChipInformation> {
        self.read_internal(connection, ReadMode::Default, options, cancel, log)
    }

    /// Identifies the target before presenting confirmation, including an already synced UART session.
    pub fn identify_target(
        &self,
        connection: &ChipConnection,
        options: &FlashOptions,
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<ChipInformation> {
        self.read_internal(connection, ReadMode::SyncedRetry, options, cancel, log)
    }

    pub fn read_confirming(
        &self,
        connection: &ChipConnection,
        confirmed: Option<&ChipInformation>,
        options: &FlashOptions,
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<ChipInformation> {
        let Some(prev) = confirmed else {
            return self.read(connection, options, cancel, log);
        };
        let observed = self.read_internal(
            connection,
            ReadMode::Confirmed(prev.probe_serial_number.as_deref()),
            options,
            cancel,
            log,
        )?;
        if !observed.same_target(prev) {
            return Err(OchetosError::coded(
                ErrorCode::TargetChanged,
                "core.cube.targetChanged",
            ));
        }
        Ok(observed)
    }

    fn read_internal(
        &self,
        connection: &ChipConnection,
        mode: ReadMode<'_>,
        options: &FlashOptions,
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<ChipInformation> {
        let (confirmed_serial, reuse_uart) = match mode {
            ReadMode::Default | ReadMode::SyncedRetry => (None, false),
            ReadMode::Confirmed(serial) => (serial, true),
        };
        let result = self.execute(
            connection,
            &[],
            options,
            ExecFlags {
                confirmed_serial,
                reuse_uart,
                timeout: Some(Duration::from_secs(12)),
                ..Default::default()
            },
            cancel,
            log,
        )?;
        let diagnostic = result.diagnostic();
        let problem = Self::last_error_line(&diagnostic);
        if matches!(mode, ReadMode::SyncedRetry)
            && (problem.is_some() || !result.succeeded())
            && matches!(connection, ChipConnection::Uart(_))
            && (self.is_present)(connection)?
        {
            return self.read_internal(connection, ReadMode::Confirmed(None), options, cancel, log);
        }
        if let Some(prob) = problem {
            return Err(OchetosError::tr_args("core.cube.connectFailed", &[&prob]));
        }
        result.require_success(&l10n::tr("core.cube.opReadChip"))?;
        let mut info = ChipInformation::parse_programmer(&diagnostic)?;
        if matches!(connection, ChipConnection::Uart(_)) {
            info.flash_bytes =
                self.measure_uart_flash(info.id, connection, options, cancel, log)?;
        }
        cancel.check()?;
        Ok(info)
    }

    fn measure_uart_flash(
        &self,
        id: u16,
        connection: &ChipConnection,
        options: &FlashOptions,
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<Option<usize>> {
        let resolved = self.cli.resolve("programmer", cancel, log)?;
        let details: ResolvedCommand = serde_json::from_slice(&resolved)
            .map_err(|_| OchetosError::tr_args("core.cube.invalidCommandInfo", &["programmer"]))?;
        let Some(db_root) = details
            .executable()
            .and_then(Path::parent)
            .and_then(Path::parent)
        else {
            return Ok(None);
        };
        let database = db_root
            .join("Data_Base")
            .join(format!("STM32_Prog_DB_0x{id:03X}.xml"));
        let Some(register) = FlashCapacityRegister::definition_at(&database)? else {
            return Ok(None);
        };

        let temp_dir = TempDir::new()?;
        let output = temp_dir.path().join("capacity.bin");
        let addr_str = format!("0x{:08X}", register.address);
        let out_str = output.to_string_lossy().into_owned();
        let result = self.execute(
            connection,
            &["--upload", &addr_str, "4", &out_str],
            options,
            ExecFlags {
                reuse_uart: true,
                timeout: Some(Duration::from_secs(10)),
                ..Default::default()
            },
            cancel,
            log,
        )?;
        if !result.succeeded() || Self::reports_error(&result.diagnostic()) {
            return Ok(None);
        }
        let data = std::fs::read(&output)?;
        if data.len() != 4 {
            return Ok(None);
        }
        let value = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
        Ok(register.bytes_from(value))
    }

    pub fn write(
        &self,
        image: &FirmwareImage,
        connection: &ChipConnection,
        confirmed: &ChipInformation,
        options: &FlashOptions,
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<()> {
        image.validate_internal_flash(confirmed.flash_bytes)?;
        let temp_dir = TempDir::new()?;
        let snapshot_path: PathBuf;
        let addr_str: String;
        let command: Vec<&str> =
            if let (Some(addr), Some(seg)) = (image.binary_address, image.segments.first()) {
                snapshot_path = temp_dir.path().join("firmware.bin");
                std::fs::write(&snapshot_path, &seg.bytes)?;
                addr_str = Self::format_hex_address(addr);
                vec!["-w", snapshot_path.to_str().unwrap_or(""), &addr_str, "-v"]
            } else {
                snapshot_path = temp_dir.path().join("firmware.hex");
                std::fs::write(&snapshot_path, image.intel_hex())?;
                vec!["-w", snapshot_path.to_str().unwrap_or(""), "-v"]
            };

        self.read_confirming(connection, Some(confirmed), options, cancel, log)?;

        let result = match self.execute(
            connection,
            &command,
            options,
            ExecFlags {
                confirmed_serial: confirmed.probe_serial_number.as_deref(),
                reuse_uart: true,
                programming: true,
                timeout: Some((self.deadline)(
                    connection.flash_method(),
                    image.byte_count(),
                )),
                ..Default::default()
            },
            cancel,
            log,
        ) {
            Ok(res) => res,
            Err(OchetosError::Timeout { result, .. }) => {
                let diag = Self::timeout_diag(result.as_ref());
                let verified = Self::reports_verification(&diag) && !Self::reports_error(&diag);
                return Err(OchetosError::flash_timed_out(FlashProgress::new(
                    if verified {
                        WriteState::Verified
                    } else {
                        WriteState::Unknown
                    },
                    ResetState::NotAttempted,
                )));
            }
            Err(err) => return Err(err),
        };

        let diag = result.diagnostic();
        if !result.succeeded() || Self::reports_error(&diag) || !Self::reports_verification(&diag) {
            return Err(OchetosError::Flash {
                message: l10n::tr("core.cube.writeFailed"),
                progress: FlashProgress::new(WriteState::Unknown, ResetState::NotAttempted),
            });
        }
        Ok(())
    }

    pub fn reset(
        &self,
        connection: &ChipConnection,
        confirmed: Option<&ChipInformation>,
        options: &FlashOptions,
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<()> {
        let result = match self.execute(
            connection,
            &["-rst"],
            options,
            ExecFlags {
                confirmed_serial: confirmed.and_then(|c| c.probe_serial_number.as_deref()),
                timeout: Some(self.reset_deadline),
                ..Default::default()
            },
            cancel,
            log,
        ) {
            Ok(res) => res,
            Err(OchetosError::Timeout { result, .. }) => {
                let diag = Self::timeout_diag(result.as_ref());
                return Err(OchetosError::flash_timed_out(FlashProgress::new(
                    WriteState::Verified,
                    if Self::reports_reset(&diag) {
                        ResetState::Confirmed
                    } else {
                        ResetState::Unconfirmed
                    },
                )));
            }
            Err(err) => return Err(err),
        };

        if !result.succeeded() || !Self::reports_reset(&result.diagnostic()) {
            return Err(OchetosError::Flash {
                message: l10n::tr("core.cube.resetUnconfirmed"),
                progress: FlashProgress::new(WriteState::Verified, ResetState::Unconfirmed),
            });
        }
        Ok(())
    }

    pub fn reset_target(
        &self,
        connection: &ChipConnection,
        confirmed: &ChipInformation,
        options: &FlashOptions,
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<()> {
        if !matches!(connection, ChipConnection::Swd(_)) {
            return Err(OchetosError::coded(
                ErrorCode::InvalidConfig,
                "core.cube.requiresSWD",
            ));
        }
        let result = self.execute(
            connection,
            &["-rst"],
            options,
            ExecFlags {
                confirmed_serial: confirmed.probe_serial_number.as_deref(),
                timeout: Some(self.reset_deadline),
                ..Default::default()
            },
            cancel,
            log,
        )?;
        if !result.succeeded() || !Self::reports_reset(&result.diagnostic()) {
            return Err(OchetosError::tr("core.cube.targetResetUnconfirmed"));
        }
        Ok(())
    }

    pub fn erase(
        &self,
        connection: &ChipConnection,
        confirmed: &ChipInformation,
        options: &FlashOptions,
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<()> {
        self.read_confirming(connection, Some(confirmed), options, cancel, log)?;
        let result = self.execute(
            connection,
            &["-e", "all"],
            options,
            ExecFlags {
                confirmed_serial: confirmed.probe_serial_number.as_deref(),
                reuse_uart: true,
                programming: true,
                timeout: Some(Duration::from_secs(90)),
                ..Default::default()
            },
            cancel,
            log,
        )?;
        let diag = result.diagnostic();
        if !result.succeeded()
            || Self::reports_error(&diag)
            || !diag
                .to_ascii_lowercase()
                .contains("mass erase successfully achieved")
        {
            return Err(OchetosError::tr("core.cube.eraseUnconfirmed"));
        }
        Ok(())
    }

    pub fn dump_flash(
        &self,
        connection: &ChipConnection,
        confirmed: &ChipInformation,
        destination: &Path,
        options: &FlashOptions,
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<usize> {
        let Some(flash_bytes) = confirmed.flash_bytes.filter(|&b| b > 0) else {
            return Err(OchetosError::tr("core.image.unknownFlashCapacity"));
        };
        self.read_confirming(connection, Some(confirmed), options, cancel, log)?;
        let temp_dir = TempDir::new()?;
        let is_hex = destination
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("hex"));
        let snapshot = temp_dir
            .path()
            .join(if is_hex { "backup.hex" } else { "backup.bin" });
        let start_addr = Self::format_hex_address(FirmwareImage::STANDARD_FLASH_START);
        let size_hex = format!("0x{flash_bytes:X}");
        let snap_str = snapshot.to_string_lossy().into_owned();

        let result = self.execute(
            connection,
            &["--upload", &start_addr, &size_hex, &snap_str],
            options,
            ExecFlags {
                confirmed_serial: confirmed.probe_serial_number.as_deref(),
                reuse_uart: true,
                timeout: Some((self.deadline)(connection.flash_method(), flash_bytes)),
                ..Default::default()
            },
            cancel,
            log,
        )?;
        if !result.succeeded() || Self::reports_error(&result.diagnostic()) {
            return Err(OchetosError::tr("core.cube.dumpFailed"));
        }
        let data = std::fs::read(&snapshot)?;
        let is_complete = if is_hex {
            let start = FirmwareImage::STANDARD_FLASH_START;
            let expected = start..(start + flash_bytes as u64);
            FirmwareImage::from_bytes(&data, "hex", None)?.ranges() == vec![expected]
        } else {
            data.len() == flash_bytes
        };
        if !is_complete {
            return Err(OchetosError::tr("core.cube.incompleteFlashDump"));
        }
        cancel.check()?;
        atomic_write_bytes(destination, &data)?;
        Ok(data.len())
    }

    pub fn read_option_bytes(
        &self,
        connection: &ChipConnection,
        options: &FlashOptions,
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<OptionBytesInfo> {
        let result = self.execute(
            connection,
            &["-ob", "displ"],
            options,
            ExecFlags {
                timeout: Some(Duration::from_secs(15)),
                ..Default::default()
            },
            cancel,
            log,
        )?;
        let diag = result.diagnostic();
        if let Some(prob) = Self::last_error_line(&diag) {
            return Err(OchetosError::tr_args(
                "core.cube.optionBytesFailed",
                &[&prob],
            ));
        }
        result.require_success(&l10n::tr("core.cube.opReadOptionBytes"))?;
        Ok(OptionBytesInfo::parse(&diag))
    }

    pub(crate) fn start_application(
        &self,
        connection: &ChipConnection,
        address: u64,
        options: &FlashOptions,
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<()> {
        let (reuse_uart, allow_disconnect, err_key) = match connection {
            ChipConnection::Uart(_) => (true, false, "core.cube.startUnconfirmed"),
            _ => (false, true, "core.cube.dfuStartUnconfirmed"),
        };
        let addr = Self::format_hex_address(address);
        let result = self.execute(
            connection,
            &["--start", &addr],
            options,
            ExecFlags {
                reuse_uart,
                allow_disconnect,
                timeout: Some(self.reset_deadline),
                ..Default::default()
            },
            cancel,
            log,
        )?;
        let diag = result.diagnostic();
        if result.succeeded()
            && !Self::reports_error(&diag)
            && diag
                .to_ascii_lowercase()
                .contains("start operation achieved successfully")
        {
            Ok(())
        } else {
            Err(OchetosError::tr(err_key))
        }
    }

    fn execute(
        &self,
        connection: &ChipConnection,
        command: &[&str],
        options: &FlashOptions,
        flags: ExecFlags<'_>,
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<CommandResult> {
        cancel.check()?;
        if !(self.is_present)(connection)? {
            return Err(OchetosError::coded(
                ErrorCode::DeviceNotFound,
                "core.cube.connectionLostBefore",
            ));
        }
        let (probes, dfu_devices) = match connection {
            ChipConnection::Swd(_) => ((self.probes)()?, Vec::new()),
            ChipConnection::Dfu(_) => (Vec::new(), (self.dfu_devices)()?),
            ChipConnection::Uart(_) => (Vec::new(), Vec::new()),
        };
        let conn_args = connection.arguments(
            &probes,
            &dfu_devices,
            flags.confirmed_serial,
            flags.reuse_uart,
            flags.programming,
            options,
        )?;
        let mut args: Vec<&str> = Vec::with_capacity(1 + conn_args.len() + command.len());
        args.push("programmer");
        args.extend(conn_args.iter().map(String::as_str));
        args.extend_from_slice(command);

        let wrapped_log: ToolLog = {
            let log = log.clone();
            std::sync::Arc::new(move |chunk| log(&ChipInformation::plain_text(chunk)))
        };
        let result = self
            .cli
            .run(&args, None, flags.timeout, cancel, &wrapped_log)?;

        if !flags.allow_disconnect && !(self.is_present)(connection)? {
            return Err(OchetosError::coded(
                ErrorCode::DeviceNotFound,
                "core.cube.connectionLostDuring",
            ));
        }
        Ok(CommandResult {
            status: result.status,
            output: ChipInformation::plain_text(&result.output),
            error_output: ChipInformation::plain_text(&result.error_output),
        })
    }

    fn timeout_diag(result: Option<&CommandResult>) -> String {
        result.map_or_default(|r| ChipInformation::plain_text(&r.diagnostic()))
    }

    fn format_hex_address(value: u64) -> String {
        format!("0x{value:08X}")
    }

    fn last_error_line(diagnostic: &str) -> Option<String> {
        diagnostic
            .lines()
            .rev()
            .find(|line| line.to_ascii_lowercase().contains("error:"))
            .map(|line| line.trim().to_string())
    }

    fn reports_error(output: &str) -> bool {
        output.lines().any(|line| {
            let lower = line.to_ascii_lowercase();
            lower.contains("error:") || lower.contains("verification failed")
        })
    }

    fn reports_verification(output: &str) -> bool {
        let lower = output.to_ascii_lowercase();
        lower.contains("download verified successfully")
            || lower.contains("verification successful")
    }

    fn reports_reset(output: &str) -> bool {
        if Self::reports_error(output) {
            return false;
        }
        let lower = output.to_ascii_lowercase();
        lower.contains("software reset is performed")
            || lower.contains("hard reset is performed")
            || lower.contains("core reset is performed")
            || lower.contains("mcu reset")
            || lower.contains("system reset")
    }
}

/// Parsed factory Flash capacity register from ST's `STM32_Prog_DB_0xXXX.xml`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FlashCapacityRegister {
    pub address: u32,
    pub mask: u32,
}

impl FlashCapacityRegister {
    pub fn definition_at(file: &Path) -> Result<Option<Self>> {
        let Some(data) = ok_if_found(std::fs::read_to_string(file))? else {
            return Ok(None);
        };
        if data.len() > 8 * 1024 * 1024 {
            return Ok(None);
        }
        let Ok(doc) = roxmltree::Document::parse(&data) else {
            return Ok(None);
        };

        let mut read_regs = Vec::new();
        let mut flash_nodes = Vec::new();
        for node in doc.descendants() {
            if node.tag_name().name().eq_ignore_ascii_case("flashsize") {
                flash_nodes.push(node);
                for child in node.children() {
                    if child.tag_name().name() == "ReadRegister" {
                        read_regs.push(child);
                    }
                }
            }
        }

        let mut defs = HashSet::new();
        if read_regs.is_empty() {
            for node in flash_nodes {
                if let Some(address) = node.attribute("address").and_then(parse_hex_prefixed) {
                    defs.insert(Self {
                        address,
                        mask: 0xFFFF,
                    });
                }
            }
        } else {
            for elem in read_regs {
                let (Some(address), Some(mask)) = (
                    elem.attribute("address").and_then(parse_hex_prefixed),
                    elem.attribute("mask")
                        .and_then(parse_hex_prefixed)
                        .filter(|&m| m > 0),
                ) else {
                    return Ok(None);
                };
                defs.insert(Self { address, mask });
            }
        }
        Ok((defs.len() == 1).then(|| defs.into_iter().next()).flatten())
    }

    #[must_use]
    pub const fn bytes_from(self, value: u32) -> Option<usize> {
        let masked = value & self.mask;
        let kib = masked >> self.mask.trailing_zeros();
        if masked != self.mask && matches!(kib, 1..=65536) {
            Some(kib as usize * 1024)
        } else {
            None
        }
    }
}

fn parse_hex_prefixed(text: &str) -> Option<u32> {
    let rest = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))?;
    u32::from_str_radix(rest, 16).ok()
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Result<Self> {
        let dir = std::env::temp_dir().join(format!("Ochetos-{}", Uuid::new_v4()));
        std::fs::create_dir(&dir)?;
        #[cfg(target_os = "macos")]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        }
        Ok(Self(dir))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_chip_info_and_option_bytes_including_rdp_levels() {
        let chip = ChipInformation::parse_programmer(
            "\x1b[32mST-LINK SN  : E1007200D0D2139393740544\x1b[0m\n\
             Voltage     : 3.21V\n\
             Device ID   : 0x410\n\
             Revision ID : Rev X\n\
             Device name : STM32F101/F102/F103 Medium-density\n\
             NVM size    : 64 KBytes\n\
             Device type : MCU\n\
             BL Version  : --\n",
        )
        .unwrap();
        assert_eq!(chip.id, 0x410);
        assert_eq!(chip.flash_bytes, Some(64 * 1024));
        assert_eq!(
            chip.probe_serial_number.as_deref(),
            Some("E1007200D0D2139393740544")
        );
        assert_eq!(chip.bootloader, None);

        let ob = OptionBytesInfo::parse(
            "OPTION BYTES BANK: 0\n\
             RDP : 0xAA (Level 0, no protection)\n\
             BOR_LEV : 0x03 (BOR Level 3)\n",
        );
        assert_eq!(ob.rdp_level, RdpLevel::Level0);
        assert!(!ob.is_read_protected());
        assert_eq!(ob.entries.len(), 2);

        let ob_half = OptionBytesInfo::parse("OPTION BYTES\nRDP : 0x55 (Level 0.5)\n");
        assert_eq!(ob_half.rdp_level, RdpLevel::LevelHalf);
        assert!(!ob_half.is_read_protected());

        let ob1 = OptionBytesInfo::parse("OPTION BYTES\nRDP : 0xBB (Read Out Protection)\n");
        assert_eq!(ob1.rdp_level, RdpLevel::Level1);
        assert!(ob1.is_read_protected());
    }

    #[test]
    fn parses_flash_capacity_register_xml() {
        let dir = std::env::temp_dir().join(format!("ochetos-xml-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("db.xml");
        std::fs::write(
            &file,
            r#"<Root><Peripheral><FlashSize><ReadRegister address="0x1FFF7A22" mask="0xFFFF"/></FlashSize></Peripheral></Root>"#,
        )
        .unwrap();
        let reg = FlashCapacityRegister::definition_at(&file)
            .unwrap()
            .unwrap();
        assert_eq!(reg.address, 0x1FFF_7A22);
        assert_eq!(reg.mask, 0xFFFF);
        assert_eq!(reg.bytes_from(512), Some(512 * 1024));
        assert_eq!(reg.bytes_from(0xFFFF), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
