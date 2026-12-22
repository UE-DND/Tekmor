use serde::Serialize;
use serde_json::{Value, json};
use std::io::Write;
use tekmor_core::cube_bundles::{CubeBundle, CubeToolStatus};
use tekmor_core::cube_cli::{ChipConnection, ChipInformation, OptionBytesInfo, RdpLevel};
use tekmor_core::error::{ErrorCode, FlashProgress, ResetState, TekmorError, WriteState};
use tekmor_core::hardware::{DFUDevice, STLinkProbe, SerialDevice};
use tekmor_core::stm32_workflow::WorkflowStage;
use tekmor_workbench::BuildDiagnosticLocation;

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
    pub error: Box<TekmorError>,
    pub partial_data: Option<Box<Value>>,
    pub exit_override: Option<i32>,
}

impl CommandFailure {
    #[must_use]
    pub fn from_error(error: TekmorError) -> Self {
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

impl From<TekmorError> for CommandFailure {
    fn from(error: TekmorError) -> Self {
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
    pub column: Option<usize>,
    pub raw: String,
}

impl DiagnosticJson {
    #[must_use]
    pub fn from_location(loc: BuildDiagnosticLocation, raw: &str) -> Self {
        Self {
            path: loc.path,
            line: loc.line,
            column: loc.column,
            raw: raw.trim().to_string(),
        }
    }
}

/// Emits one schema v1 JSON line to stdout in `--jsonl` mode.
pub fn emit_event(mode: OutputMode, event: &str, payload: Value) {
    if mode != OutputMode::Jsonl {
        return;
    }
    let mut obj = serde_json::Map::new();
    obj.insert("schemaVersion".into(), json!(SCHEMA_VERSION));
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
                "error": Value::Null,
            }));
        }
        OutputMode::Human => {}
    }
}

pub fn emit_failure(mode: OutputMode, failure: &CommandFailure) {
    let err_json = error_json(&failure.error);
    let data = failure
        .partial_data
        .as_deref()
        .cloned()
        .unwrap_or(Value::Null);
    match mode {
        OutputMode::Json => {
            write_json_line(&json!({
                "schemaVersion": SCHEMA_VERSION,
                "ok": false,
                "command": failure.command,
                "data": data,
                "error": err_json,
            }));
        }
        OutputMode::Jsonl => {
            write_json_line(&json!({
                "schemaVersion": SCHEMA_VERSION,
                "event": "result",
                "ok": false,
                "command": failure.command,
                "data": data,
                "error": err_json,
            }));
        }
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
        "error": Value::Null,
    })
}

#[must_use]
pub fn error_json(err: &TekmorError) -> Value {
    json!({
        "code": err.code().as_str(),
        "message": err.to_string(),
        "flashProgress": err.flash_progress().map(flash_progress_json),
    })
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
    json!({
        "id": dev.id,
        "label": dev.label,
        "isUsb": dev.is_usb,
        "productName": dev.product_name,
        "usbIdentity": dev.usb_identity.as_ref().map(|u| json!({
            "vendorId": format!("0x{:04X}", u.vendor_id),
            "productId": format!("0x{:04X}", u.product_id),
            "serialNumber": u.serial_number,
            "interfaceNumber": u.interface_number,
        })),
    })
}

#[must_use]
pub fn probe_json(probe: &STLinkProbe) -> Value {
    json!({
        "id": probe.id,
        "label": probe.label,
        "serialNumber": probe.serial_number,
    })
}

#[must_use]
pub fn dfu_json(dev: &DFUDevice) -> Value {
    json!({
        "id": dev.id,
        "label": dev.label,
        "serialNumber": dev.serial_number,
    })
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
pub fn chip_json(chip: &ChipInformation) -> Value {
    json!({
        "id": chip.id_label(),
        "idValue": chip.id,
        "name": chip.name,
        "flashBytes": chip.flash_bytes,
        "flashKiB": chip.flash_bytes.map(|b| b / 1024),
        "revision": chip.revision,
        "bootloader": chip.bootloader,
        "voltage": chip.voltage,
        "probeSerialNumber": chip.probe_serial_number,
    })
}

#[must_use]
pub fn option_bytes_json(info: &OptionBytesInfo) -> Value {
    let rdp_level = match info.rdp_level {
        RdpLevel::Level0 => "level0",
        RdpLevel::LevelHalf => "level0.5",
        RdpLevel::Level1 => "level1",
        RdpLevel::Level2 => "level2",
        RdpLevel::Unknown => "unknown",
    };
    let entries: Vec<Value> = info
        .entries
        .iter()
        .map(|e| {
            json!({
                "name": e.name,
                "value": e.value,
                "description": e.description,
            })
        })
        .collect();
    json!({
        "rdpLevel": rdp_level,
        "rdpValue": info.rdp_value,
        "isReadProtected": info.is_read_protected(),
        "entries": entries,
    })
}

#[must_use]
pub fn bundle_json(bundle: &CubeBundle) -> Value {
    json!({
        "name": bundle.name,
        "version": bundle.version,
        "platform": bundle.platform,
        "path": bundle.path.as_ref().map(|p| p.display().to_string()),
        "installed": bundle.installed,
    })
}

#[must_use]
pub fn tool_status_json(status: &CubeToolStatus) -> Value {
    json!({
        "buildReady": status.build_issue.is_none(),
        "programmerReady": status.programmer_issue.is_none(),
        "buildIssue": status.build_issue,
        "programmerIssue": status.programmer_issue,
        "buildBundles": status.build_bundles.iter().map(bundle_json).collect::<Vec<_>>(),
        "programmerBundles": status.programmer_bundles.iter().map(bundle_json).collect::<Vec<_>>(),
        "previousBundles": status.previous_bundles.iter().map(bundle_json).collect::<Vec<_>>(),
        "obsoleteBundles": status.obsolete_bundles.iter().map(bundle_json).collect::<Vec<_>>(),
    })
}
