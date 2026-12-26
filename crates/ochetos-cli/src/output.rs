use ochetos_core::cube_bundles::{CubeBundle, CubeToolStatus};
use ochetos_core::cube_cli::{ChipConnection, ChipInformation, OptionBytesInfo, RdpLevel};
use ochetos_core::error::{ErrorCode, FlashProgress, OchetosError, ResetState, WriteState};
use ochetos_core::hardware::{DFUDevice, STLinkProbe, SerialDevice};
use ochetos_core::stm32_workflow::WorkflowStage;
use ochetos_workbench::BuildDiagnosticLocation;
use serde::Serialize;
use serde_json::{Value, json};
use std::io::Write;

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum OutputMode {
    Human,
    Json,
    Jsonl,
}

impl OutputMode {
    #[must_use]
    pub const fn is_structured(self) -> bool {
        !matches!(self, Self::Human)
    }
}

/// Structured command failure preserving optional partial data (e.g. identified chip on exit `4`).
#[derive(Debug)]
pub struct CommandFailure {
    pub command: &'static str,
    pub error: Box<OchetosError>,
    pub partial_data: Option<Box<Value>>,
    pub exit_override: Option<i32>,
}

impl CommandFailure {
    #[must_use]
    pub fn from_error(error: OchetosError) -> Self {
        Self {
            command: "cli",
            error: Box::new(error),
            partial_data: None,
            exit_override: None,
        }
    }

    #[must_use]
    pub const fn with_command(mut self, command: &'static str) -> Self {
        self.command = command;
        self
    }

    #[must_use]
    pub fn with_data(mut self, data: Value) -> Self {
        self.partial_data = Some(Box::new(data));
        self
    }

    #[must_use]
    pub const fn with_exit(mut self, code: i32) -> Self {
        self.exit_override = Some(code);
        self
    }

    #[must_use]
    pub fn exit_code(&self) -> i32 {
        self.exit_override
            .unwrap_or_else(|| exit_code_for(self.error.code()))
    }
}

impl From<OchetosError> for CommandFailure {
    fn from(error: OchetosError) -> Self {
        Self::from_error(error)
    }
}

/// Maps language-independent [`ErrorCode`] values to deterministic CLI exit codes.
#[must_use]
pub const fn exit_code_for(code: ErrorCode) -> i32 {
    match code {
        ErrorCode::ToolFailed | ErrorCode::Io => 1,
        ErrorCode::InvalidArgs | ErrorCode::InvalidConfig | ErrorCode::MissingBinaryAddress => 2,
        ErrorCode::DeviceNotFound | ErrorCode::DeviceAmbiguous | ErrorCode::ToolMissing => 3,
        ErrorCode::ConfirmRequired => 4,
        ErrorCode::PortBusy | ErrorCode::ToolchainBusy => 5,
        ErrorCode::TargetChanged => 6,
        ErrorCode::FlashUnverified | ErrorCode::ResetUnconfirmed => 7,
        ErrorCode::Timeout => 124,
        ErrorCode::Cancelled => 130,
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticJson {
    pub path: String,
    pub line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<usize>,
    pub message: String,
}

impl DiagnosticJson {
    #[must_use]
    pub fn from_location(loc: BuildDiagnosticLocation, raw: &str) -> Self {
        let trimmed = raw.trim();
        let message = strip_diagnostic_prefix(trimmed, &loc);
        Self {
            path: loc.path,
            line: loc.line,
            column: loc.column,
            message,
        }
    }
}

fn strip_diagnostic_prefix(trimmed: &str, loc: &BuildDiagnosticLocation) -> String {
    let Some(rest) = trimmed.strip_prefix(&loc.path) else {
        return trimmed.to_string();
    };
    let Some(rest) = rest.strip_prefix(':') else {
        return trimmed.to_string();
    };
    let rest = rest.trim_start_matches(|ch: char| ch.is_ascii_digit());
    let rest = if let Some(after) = rest.strip_prefix(':')
        && let Some((column, message)) = after.split_once(':')
        && !column.is_empty()
        && column.bytes().all(|b| b.is_ascii_digit())
    {
        message
    } else {
        rest
    };
    let stripped = rest
        .strip_prefix(':')
        .map_or(rest, str::trim_start)
        .trim_start();
    if stripped.is_empty() {
        trimmed.to_string()
    } else {
        stripped.to_string()
    }
}

/// Inserts `value` into `map` only when `Some`.
pub fn insert_opt(map: &mut serde_json::Map<String, Value>, key: &str, value: Option<Value>) {
    if let Some(v) = value {
        map.insert(key.into(), v);
    }
}

/// Inserts `value` into `map` only when it is a non-empty string.
pub fn insert_non_empty_str(
    map: &mut serde_json::Map<String, Value>,
    key: &str,
    value: Option<&str>,
) {
    if let Some(v) = value
        && !v.is_empty()
    {
        map.insert(key.into(), json!(v));
    }
}

/// Emits one schema v1 JSON event line to stdout in `--jsonl` mode.
///
/// Intermediate events omit `schemaVersion`; the terminal `result` event carries it.
pub fn emit_event(mode: OutputMode, event: &str, payload: Value) {
    if mode != OutputMode::Jsonl {
        return;
    }
    let mut obj = serde_json::Map::new();
    obj.insert("event".into(), json!(event));
    if let Value::Object(extra) = payload {
        obj.extend(extra);
    }
    write_json_line(&Value::Object(obj));
}

pub fn emit_success(mode: OutputMode, command: &str, data: &Value) {
    match mode {
        OutputMode::Json => write_json_line(&success_envelope(command, data)),
        OutputMode::Jsonl => {
            write_json_line(&json!({
                "schemaVersion": SCHEMA_VERSION,
                "event": "result",
                "ok": true,
                "command": command,
                "data": data,
            }));
        }
        OutputMode::Human => {}
    }
}

pub fn emit_failure(mode: OutputMode, failure: &CommandFailure) {
    let err_json = error_json(&failure.error);
    let mut obj = serde_json::Map::new();
    obj.insert("schemaVersion".into(), json!(SCHEMA_VERSION));
    if mode == OutputMode::Jsonl {
        obj.insert("event".into(), json!("result"));
    }
    obj.insert("ok".into(), json!(false));
    obj.insert("command".into(), json!(failure.command));
    if let Some(ref data) = failure.partial_data
        && !data.is_null()
    {
        obj.insert("data".into(), (**data).clone());
    }
    obj.insert("error".into(), err_json);
    match mode {
        OutputMode::Json | OutputMode::Jsonl => write_json_line(&Value::Object(obj)),
        OutputMode::Human => {
            let _ = writeln!(std::io::stderr(), "{}", failure.error);
        }
    }
}

#[must_use]
pub fn success_envelope(command: &str, data: &Value) -> Value {
    json!({
        "schemaVersion": SCHEMA_VERSION,
        "ok": true,
        "command": command,
        "data": data,
    })
}

#[must_use]
pub fn error_json(err: &OchetosError) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert("code".into(), json!(err.code().as_str()));
    obj.insert("message".into(), json!(err.to_string()));
    insert_opt(
        &mut obj,
        "flashProgress",
        err.flash_progress().map(flash_progress_json),
    );
    Value::Object(obj)
}

fn write_json_line(value: &Value) {
    if let Ok(line) = serde_json::to_string(value) {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{line}");
        let _ = out.flush();
    }
}

#[must_use]
pub fn flash_progress_json(progress: FlashProgress) -> Value {
    json!({
        "write": match progress.write {
            WriteState::NotStarted => "notStarted",
            WriteState::Unknown => "unknown",
            WriteState::Verified => "verified",
        },
        "reset": match progress.reset {
            ResetState::NotAttempted => "notAttempted",
            ResetState::Unconfirmed => "unconfirmed",
            ResetState::Confirmed => "confirmed",
        },
    })
}

#[must_use]
pub fn stage_name(stage: &WorkflowStage) -> String {
    match stage {
        WorkflowStage::ListingPresets => "listingPresets".into(),
        WorkflowStage::Configuring => "configuring".into(),
        WorkflowStage::Building(target) => format!("building:{target}"),
        WorkflowStage::CheckingFirmware => "checkingFirmware".into(),
        WorkflowStage::ReadingChip => "readingChip".into(),
        WorkflowStage::ReadingFlash => "readingFlash".into(),
        WorkflowStage::Writing => "writing".into(),
        WorkflowStage::Resetting => "resetting".into(),
        WorkflowStage::StartingApplication => "startingApplication".into(),
        WorkflowStage::ResettingTarget => "resettingTarget".into(),
        WorkflowStage::Erasing => "erasing".into(),
    }
}

#[must_use]
pub fn serial_device_json(dev: &SerialDevice) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert("id".into(), json!(dev.id));
    if dev.label != dev.id {
        obj.insert("label".into(), json!(dev.label));
    }
    if dev.is_usb {
        obj.insert("isUsb".into(), json!(true));
    }
    insert_non_empty_str(&mut obj, "productName", dev.product_name.as_deref());
    if let Some(ref u) = dev.usb_identity {
        let mut usb = serde_json::Map::new();
        usb.insert("vendorId".into(), json!(format!("0x{:04X}", u.vendor_id)));
        usb.insert("productId".into(), json!(format!("0x{:04X}", u.product_id)));
        usb.insert("serialNumber".into(), json!(u.serial_number));
        insert_opt(
            &mut usb,
            "interfaceNumber",
            u.interface_number.map(|n| json!(n)),
        );
        obj.insert("usbIdentity".into(), Value::Object(usb));
    }
    Value::Object(obj)
}

#[must_use]
pub fn probe_json(probe: &STLinkProbe) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert("label".into(), json!(probe.label));
    insert_non_empty_str(&mut obj, "serialNumber", probe.serial_number.as_deref());
    Value::Object(obj)
}

#[must_use]
pub fn dfu_json(dev: &DFUDevice) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert("label".into(), json!(dev.label));
    insert_non_empty_str(&mut obj, "serialNumber", dev.serial_number.as_deref());
    Value::Object(obj)
}

#[must_use]
pub fn devices_json(probes: &[STLinkProbe], dfu: &[DFUDevice], serial: &[SerialDevice]) -> Value {
    let mut obj = serde_json::Map::new();
    if !probes.is_empty() {
        obj.insert(
            "swd".into(),
            json!(probes.iter().map(probe_json).collect::<Vec<_>>()),
        );
    }
    if !dfu.is_empty() {
        obj.insert(
            "dfu".into(),
            json!(dfu.iter().map(dfu_json).collect::<Vec<_>>()),
        );
    }
    if !serial.is_empty() {
        obj.insert(
            "serial".into(),
            json!(serial.iter().map(serial_device_json).collect::<Vec<_>>()),
        );
    }
    Value::Object(obj)
}

#[must_use]
pub fn connection_probe_sn(conn: &ChipConnection) -> Option<&str> {
    match conn {
        ChipConnection::Swd(probe) => probe.serial_number.as_deref(),
        ChipConnection::Dfu(_) | ChipConnection::Uart(_) => None,
    }
}

#[must_use]
pub fn connection_json(conn: &ChipConnection) -> Value {
    match conn {
        ChipConnection::Uart(dev) => json!({
            "method": "uart",
            "device": serial_device_json(dev),
        }),
        ChipConnection::Swd(probe) => json!({
            "method": "swd",
            "device": probe_json(probe),
        }),
        ChipConnection::Dfu(dev) => json!({
            "method": "dfu",
            "device": dfu_json(dev),
        }),
    }
}

#[must_use]
pub fn chip_json(chip: &ChipInformation, omit_probe_sn: Option<&str>) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert("id".into(), json!(chip.id_label()));
    insert_non_empty_str(&mut obj, "name", chip.name.as_deref());
    if let Some(bytes) = chip.flash_bytes {
        if bytes.is_multiple_of(1024) {
            obj.insert("flashKiB".into(), json!(bytes / 1024));
        } else {
            obj.insert("flashBytes".into(), json!(bytes));
        }
    }
    insert_non_empty_str(&mut obj, "revision", chip.revision.as_deref());
    insert_non_empty_str(&mut obj, "bootloader", chip.bootloader.as_deref());
    insert_non_empty_str(&mut obj, "voltage", chip.voltage.as_deref());
    if let Some(ref sn) = chip.probe_serial_number
        && omit_probe_sn != Some(sn.as_str())
    {
        obj.insert("probeSerialNumber".into(), json!(sn));
    }
    Value::Object(obj)
}

#[must_use]
pub fn option_bytes_json(info: &OptionBytesInfo, rdp_only: bool, verbose: bool) -> Value {
    let rdp_level = match info.rdp_level {
        RdpLevel::Level0 => "level0",
        RdpLevel::LevelHalf => "level0.5",
        RdpLevel::Level1 => "level1",
        RdpLevel::Level2 => "level2",
        RdpLevel::Unknown => "unknown",
    };
    let mut obj = serde_json::Map::new();
    obj.insert("rdpLevel".into(), json!(rdp_level));
    insert_non_empty_str(&mut obj, "rdpValue", info.rdp_value.as_deref());
    if !rdp_only && !info.entries.is_empty() {
        let entries: Vec<Value> = info
            .entries
            .iter()
            .map(|e| {
                let mut entry = serde_json::Map::new();
                entry.insert("name".into(), json!(e.name));
                entry.insert("value".into(), json!(e.value));
                if verbose {
                    insert_non_empty_str(&mut entry, "description", e.description.as_deref());
                }
                Value::Object(entry)
            })
            .collect();
        obj.insert("entries".into(), Value::Array(entries));
    }
    Value::Object(obj)
}

#[must_use]
pub fn bundle_json(bundle: &CubeBundle) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert("name".into(), json!(bundle.name));
    if !bundle.version.is_empty() {
        obj.insert("version".into(), json!(bundle.version));
    }
    obj.insert("platform".into(), json!(bundle.platform));
    insert_opt(
        &mut obj,
        "path",
        bundle.path.as_ref().map(|p| json!(p.display().to_string())),
    );
    obj.insert("installed".into(), json!(bundle.installed));
    Value::Object(obj)
}

#[must_use]
pub fn tool_status_json(status: &CubeToolStatus, verbose: bool) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert("buildReady".into(), json!(status.build_issue.is_none()));
    obj.insert(
        "programmerReady".into(),
        json!(status.programmer_issue.is_none()),
    );
    insert_non_empty_str(&mut obj, "buildIssue", status.build_issue.as_deref());
    insert_non_empty_str(
        &mut obj,
        "programmerIssue",
        status.programmer_issue.as_deref(),
    );
    if verbose {
        if !status.build_bundles.is_empty() {
            obj.insert(
                "buildBundles".into(),
                json!(
                    status
                        .build_bundles
                        .iter()
                        .map(bundle_json)
                        .collect::<Vec<_>>()
                ),
            );
        }
        if !status.programmer_bundles.is_empty() {
            obj.insert(
                "programmerBundles".into(),
                json!(
                    status
                        .programmer_bundles
                        .iter()
                        .map(bundle_json)
                        .collect::<Vec<_>>()
                ),
            );
        }
        if !status.previous_bundles.is_empty() {
            obj.insert(
                "previousBundles".into(),
                json!(
                    status
                        .previous_bundles
                        .iter()
                        .map(bundle_json)
                        .collect::<Vec<_>>()
                ),
            );
        }
        if !status.obsolete_bundles.is_empty() {
            obj.insert(
                "obsoleteBundles".into(),
                json!(
                    status
                        .obsolete_bundles
                        .iter()
                        .map(bundle_json)
                        .collect::<Vec<_>>()
                ),
            );
        }
    } else if !status.obsolete_bundles.is_empty() {
        obj.insert("obsoleteCount".into(), json!(status.obsolete_bundles.len()));
    }
    Value::Object(obj)
}
