use crate::args::{
    FlashMethodArg, GlobalArgs, LineEndingArg, MonitorAfterFlashArgs, SerialAction,
    SerialConfigArgs, SerialPortArgs, SerialSendPayloadArgs, SwdModeArg, TargetArgs,
};
use crate::commands::{ensure_tools, flash_options, inst_cube};
use crate::output::{CommandFailure, OutputMode, emit_event, insert_opt, serial_device_json};
use crate::target::resolve_flash_connection;
use ochetos_core::cli_support::read_line_cancellable;
use ochetos_core::command_runner::{CancelToken, ToolLog};
use ochetos_core::cube_cli::ChipConnection;
use ochetos_core::error::{ErrorCode, OchetosError, Result};
use ochetos_core::hardware::{DeviceDiscovery, SerialConnection, SerialDecoder, SerialDevice};
use ochetos_core::l10n;
use ochetos_core::project::{FlashMethod, Parity, ProjectConfiguration, SerialSettings};
use ochetos_core::serial_traffic::{SerialCommand, SerialFormat, SerialHexView};
use ochetos_core::stm32_workflow::{
    STM32Workflow, WorkflowAction, WorkflowContext, WorkflowEvent, WorkflowInteraction,
};
use regex::Regex;
use serde_json::{Value, json};
use std::io::{IsTerminal, Read, Write};
use std::num::NonZeroUsize;
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const DEFAULT_JSON_OUTPUT_BYTES: usize = 64 * 1024;
const RX_COALESCE_BYTES: usize = 1024;

enum RxEvent {
    Bytes(Vec<u8>),
    Disconnected(String),
}

struct OpenSerial {
    device: SerialDevice,
    conn: Arc<SerialConnection>,
    rx: mpsc::Receiver<RxEvent>,
}

impl OpenSerial {
    fn open(device: SerialDevice, settings: &SerialSettings) -> Result<Self> {
        let (rx_tx, rx_rx) = mpsc::channel::<RxEvent>();
        let rx_data_tx = rx_tx.clone();
        let conn = SerialConnection::open(
            device.clone(),
            settings,
            move |chunk| {
                let _ = rx_data_tx.send(RxEvent::Bytes(chunk.to_vec()));
            },
            move |msg| {
                let _ = rx_tx.send(RxEvent::Disconnected(msg.to_string()));
            },
        )?;
        Ok(Self {
            device,
            conn: Arc::new(conn),
            rx: rx_rx,
        })
    }

    fn close(&self) {
        self.conn.close();
    }
}

/// Prepared post-flash serial monitor handle (opened early on SWD to avoid missing boot logs).
pub struct PendingSerialMonitor {
    device: SerialDevice,
    settings: SerialSettings,
    stop: StopSpec,
    open: Option<OpenSerial>,
}

impl PendingSerialMonitor {
    pub fn prepare(
        args: &MonitorAfterFlashArgs,
        open_before_flash: bool,
    ) -> std::result::Result<Option<Self>, CommandFailure> {
        if args.duration.is_none() && args.until.is_none() {
            return Ok(None);
        }
        let port_args = SerialPortArgs {
            port: args.port.clone(),
            usb_sn: None,
        };
        let device = resolve_serial_port(&port_args)?;
        let settings = SerialSettings {
            baud: args.baud.unwrap_or(115_200),
            parity: Parity::None,
            stop_bits: 1,
        };
        settings.validate()?;
        let stop = StopSpec {
            duration: args.duration,
            lines: None,
            bytes: None,
            until: args.until.clone(),
            until_regex: None,
        };
        let open = if open_before_flash {
            Some(OpenSerial::open(device.clone(), &settings)?)
        } else {
            None
        };
        Ok(Some(Self {
            device,
            settings,
            stop,
            open,
        }))
    }

    pub fn finish(
        mut self,
        mode: OutputMode,
        cancel: &CancelToken,
    ) -> std::result::Result<Value, CommandFailure> {
        let open = match self.open.take() {
            Some(already) => already,
            None => OpenSerial::open(self.device.clone(), &self.settings)?,
        };
        monitor_open(
            open,
            SerialFormat::Text,
            false,
            None,
            &self.stop,
            false,
            DEFAULT_JSON_OUTPUT_BYTES,
            mode,
            cancel,
        )
        .map_err(CommandFailure::from_error)
    }
}

impl Drop for PendingSerialMonitor {
    fn drop(&mut self) {
        if let Some(ref open) = self.open {
            open.close();
        }
    }
}

struct ResetInteraction {
    connection: ChipConnection,
}

impl WorkflowInteraction for ResetInteraction {
    fn select_flash_connection(&self, _method: FlashMethod) -> Result<(ChipConnection, usize)> {
        Ok((self.connection.clone(), 1))
    }

    fn check_tools(&self, _build: bool, _programmer: bool, _cancel: &CancelToken) -> Result<()> {
        Ok(())
    }

    fn receive(&self, _event: WorkflowEvent) {}
}

#[derive(Default)]
struct StopSpec {
    duration: Option<Duration>,
    lines: Option<NonZeroUsize>,
    bytes: Option<NonZeroUsize>,
    until: Option<String>,
    until_regex: Option<Regex>,
}

impl StopSpec {
    const fn has_any(&self) -> bool {
        self.duration.is_some()
            || self.lines.is_some()
            || self.bytes.is_some()
            || self.until.is_some()
            || self.until_regex.is_some()
    }

    // A single driver read may contain both the last requested byte/line and the
    // start of the next message. Count, decode and search only the accepted prefix.
    fn accept<'a>(
        &self,
        data: &'a [u8],
        bytes: &mut usize,
        lines: &mut usize,
    ) -> (&'a [u8], Option<&'static str>) {
        let mut reason = None;
        let mut len = data.len();
        if let Some(limit) = self.bytes
            && let remaining = limit.get().saturating_sub(*bytes)
            && remaining <= len
        {
            len = remaining;
            reason = Some("bytes");
        }
        for (i, byte) in data[..len].iter().enumerate() {
            if *byte == b'\n' {
                *lines = lines.saturating_add(1);
                if self.lines.is_some_and(|limit| *lines >= limit.get()) {
                    len = i + 1;
                    reason = Some("lines");
                    break;
                }
            }
        }
        *bytes = bytes.saturating_add(len);
        (&data[..len], reason)
    }

    fn matches(&self, window: &mut String, text: &str) -> bool {
        if text.is_empty() || !self.waits_for_match() {
            return false;
        }
        window.push_str(text);
        let keep = if let Some(needle) = &self.until {
            if window.contains(needle) {
                return true;
            }
            // Only a suffix shorter than the literal can straddle the next read.
            needle.len().saturating_sub(1)
        } else {
            if self
                .until_regex
                .as_ref()
                .is_some_and(|re| re.is_match(window))
            {
                return true;
            }
            // Test the whole window before trimming, including matches crossing 64 KiB.
            if window.len() <= 64 * 1024 {
                return false;
            }
            32 * 1024
        };
        if window.len() > keep {
            let safe = window.ceil_char_boundary(window.len() - keep);
            window.drain(..safe);
        }
        false
    }

    const fn waits_for_match(&self) -> bool {
        self.until.is_some() || self.until_regex.is_some()
    }
}

pub fn run(
    action: SerialAction,
    global: &GlobalArgs,
    mode: OutputMode,
    cancel: &CancelToken,
) -> std::result::Result<(&'static str, Value), CommandFailure> {
    let quiet = global.quiet;
    match action {
        SerialAction::List => {
            let ports = DeviceDiscovery::serial()
                .map_err(|e| CommandFailure::from_error(e).with_command("serial.list"))?;
            if mode == OutputMode::Human {
                for p in &ports {
                    println!("{}\t{}", p.id, p.label);
                }
            }
            let serial = ports.iter().map(serial_device_json).collect::<Vec<_>>();
            let mut data = serde_json::Map::new();
            if !serial.is_empty() {
                data.insert("serial".into(), Value::Array(serial));
            }
            Ok(("serial.list", Value::Object(data)))
        }
        SerialAction::Send {
            port,
            config,
            payload,
            line_ending,
        } => {
            let settings = build_settings(&config)
                .map_err(|e| CommandFailure::from_error(e).with_command("serial.send"))?;
            let bytes = encode_send_payload(&payload, line_ending)
                .map_err(|e| CommandFailure::from_error(e).with_command("serial.send"))?;
            let device = resolve_serial_port(&port).map_err(|f| f.with_command("serial.send"))?;
            let conn = SerialConnection::open(device.clone(), &settings, |_| {}, |_| {})
                .map_err(|e| CommandFailure::from_error(e).with_command("serial.send"))?;
            let send_res = conn.send(&bytes);
            conn.close();
            send_res.map_err(|e| CommandFailure::from_error(e).with_command("serial.send"))?;
            if mode == OutputMode::Human && !quiet {
                println!("Sent {} bytes to {}", bytes.len(), device.id);
            }
            Ok((
                "serial.send",
                json!({
                    "port": device.id,
                    "txBytes": bytes.len(),
                }),
            ))
        }
        SerialAction::Monitor {
            port,
            config,
            format,
            timestamp,
            send,
            send_hex,
            send_file,
            line_ending,
            duration,
            lines,
            bytes,
            until,
            until_regex,
            max_bytes,
            reset,
            probe_sn,
            swd_mode,
            swd_freq_khz,
            interactive,
        } => {
            let cmd = "serial.monitor";
            let res = (|| -> std::result::Result<Value, CommandFailure> {
                let regex = until_regex
                    .as_deref()
                    .map(|pat| {
                        Regex::new(pat).map_err(|_| {
                            OchetosError::coded_args(
                                ErrorCode::InvalidArgs,
                                "cli.invalidRegex",
                                &[pat],
                            )
                        })
                    })
                    .transpose()?;
                let stop = StopSpec {
                    duration,
                    lines,
                    bytes,
                    until,
                    until_regex: regex,
                };
                if !interactive && !stop.has_any() {
                    return Err(OchetosError::coded(
                        ErrorCode::InvalidArgs,
                        "cli.missingMonitorStop",
                    )
                    .into());
                }
                if interactive && !std::io::stdin().is_terminal() {
                    return Err(OchetosError::coded(
                        ErrorCode::InvalidArgs,
                        "cli.interactiveRequiresTty",
                    )
                    .into());
                }

                let settings = build_settings(&config)?;
                let initial_tx = encode_optional_send(
                    send.as_deref(),
                    send_hex.as_deref(),
                    send_file.as_deref(),
                    line_ending,
                )?;
                let reset_plan = if reset {
                    let hw = TargetArgs {
                        method: Some(FlashMethodArg::Swd),
                        probe_sn,
                        swd_mode: swd_mode.unwrap_or(SwdModeArg::Normal),
                        swd_freq_khz,
                        ..Default::default()
                    };
                    let cli = inst_cube(global)?;
                    ensure_tools(&cli, false, true, cancel)?;
                    let (conn, method) = resolve_flash_connection(&hw)?;
                    let opts = flash_options(&hw)?;
                    Some((cli, conn, method, opts))
                } else {
                    None
                };

                let device = resolve_serial_port(&port)?;
                let open = OpenSerial::open(device, &settings)?;

                if let Some((cli, connection, method, options)) = reset_plan {
                    let cfg = ProjectConfiguration {
                        flash: method,
                        flash_options: options,
                        ..Default::default()
                    };
                    let ctx = WorkflowContext {
                        project: None,
                        configuration: cfg,
                        cube: Some(cli),
                        confirmed_target: None,
                        target_connection: Some(connection.clone()),
                        configure_fresh: false,
                    };
                    let interaction = ResetInteraction { connection };
                    let log: ToolLog = Arc::new(move |chunk: &str| {
                        if mode == OutputMode::Human && !quiet {
                            let mut err = std::io::stderr().lock();
                            let _ = write!(err, "{chunk}");
                            let _ = err.flush();
                        }
                    });
                    if let Err(err) = STM32Workflow::new().execute(
                        WorkflowAction::ResetTarget,
                        &ctx,
                        &interaction,
                        cancel,
                        &log,
                    ) {
                        open.close();
                        return Err(err.into());
                    }
                }

                let max_json_bytes = max_bytes.map_or(DEFAULT_JSON_OUTPUT_BYTES, NonZeroUsize::get);
                monitor_open(
                    open,
                    format.to_core(),
                    timestamp,
                    initial_tx.as_deref(),
                    &stop,
                    interactive,
                    max_json_bytes,
                    mode,
                    cancel,
                )
                .map_err(CommandFailure::from_error)
            })();
            res.map(|data| (cmd, data))
                .map_err(|failure| failure.with_command(cmd))
        }
    }
}

#[expect(clippy::too_many_arguments)]
fn monitor_open(
    open: OpenSerial,
    format: SerialFormat,
    timestamp: bool,
    initial_tx: Option<&[u8]>,
    stop: &StopSpec,
    interactive: bool,
    max_json_bytes: usize,
    mode: OutputMode,
    cancel: &CancelToken,
) -> Result<Value> {
    let OpenSerial {
        device,
        conn,
        rx: rx_rx,
    } = open;

    let start = Instant::now();
    let mut tx_bytes = 0usize;

    if let Some(payload) = initial_tx {
        if let Err(err) = conn.send(payload) {
            conn.close();
            return Err(err);
        }
        tx_bytes = payload.len();
        let ts_ms = start.elapsed().as_millis() as u64;
        let tx_data = match format {
            SerialFormat::Text => String::from_utf8_lossy(payload).into_owned(),
            SerialFormat::Hex => SerialCommand::format_hex(payload),
        };
        emit_event(
            mode,
            "tx",
            json!({
                "tsMs": ts_ms,
                "data": tx_data,
                "bytes": payload.len(),
            }),
        );
    }

    if interactive {
        let tx_conn = conn.clone();
        let tx_cancel = cancel.clone();
        std::thread::Builder::new()
            .name("ochetos-cli-stdin".into())
            .spawn(move || {
                while !tx_cancel.is_cancelled() {
                    match read_line_cancellable(&tx_cancel) {
                        Ok(Some(line)) => {
                            if tx_conn.send(line.as_bytes()).is_err() {
                                break;
                            }
                        }
                        Ok(None) | Err(_) => break,
                    }
                }
            })
            .map_err(|e| OchetosError::Io(e.to_string()))?;
    }

    let mut decoder = SerialDecoder::new();
    let mut hex_view = SerialHexView::new();
    let mut rx_bytes = 0usize;
    let mut rx_lines = 0usize;
    let mut matched_window = String::new();
    let mut json_output = String::new();
    let mut json_truncated = false;
    let mut pending_rx = String::new();
    let mut pending_ts = 0u64;

    let stop_reason = loop {
        if cancel.is_cancelled() {
            flush_rx_batch(mode, format, &mut pending_rx, pending_ts, true);
            conn.close();
            return Err(OchetosError::Cancelled);
        }
        if let Some(limit) = stop.duration
            && start.elapsed() >= limit
        {
            flush_rx_batch(mode, format, &mut pending_rx, pending_ts, true);
            if stop.waits_for_match() {
                conn.close();
                return Err(OchetosError::Timeout {
                    message: ochetos_core::l10n::tr("cli.serialUntilTimeout"),
                    result: None,
                });
            }
            break "duration";
        }

        let wait = stop.duration.map_or_else(
            || Duration::from_millis(50),
            |limit| {
                limit
                    .saturating_sub(start.elapsed())
                    .min(Duration::from_millis(50))
            },
        );
        match rx_rx.recv_timeout(wait) {
            Ok(RxEvent::Bytes(chunk)) => {
                let (chunk, stop_reason) = stop.accept(&chunk, &mut rx_bytes, &mut rx_lines);
                let mut decoded_text = if format == SerialFormat::Text || stop.waits_for_match() {
                    decoder.append(chunk)
                } else {
                    String::new()
                };
                if stop_reason.is_some() {
                    decoded_text.push_str(&decoder.finish());
                }
                let matched = stop.matches(&mut matched_window, &decoded_text);
                let display = match format {
                    SerialFormat::Text => decoded_text,
                    SerialFormat::Hex => hex_view.append(chunk),
                };
                if !display.is_empty() {
                    let ts_ms = start.elapsed().as_millis() as u64;
                    match mode {
                        OutputMode::Jsonl => {
                            if pending_rx.is_empty() {
                                pending_ts = ts_ms;
                            }
                            pending_rx.push_str(&display);
                            flush_rx_batch(mode, format, &mut pending_rx, pending_ts, false);
                        }
                        OutputMode::Json => {
                            if !json_truncated {
                                let remaining = max_json_bytes.saturating_sub(json_output.len());
                                if display.len() <= remaining {
                                    json_output.push_str(&display);
                                } else {
                                    let cut = display.floor_char_boundary(remaining);
                                    json_output.push_str(&display[..cut]);
                                    json_truncated = true;
                                }
                            }
                        }
                        OutputMode::Human => {
                            let mut out = std::io::stdout().lock();
                            if timestamp {
                                let _ = write!(out, "[{ts_ms:>6}ms] ");
                            }
                            let _ = write!(out, "{display}");
                            let _ = out.flush();
                        }
                    }
                }

                if matched {
                    break "matched";
                }
                if let Some(reason) = stop_reason {
                    break reason;
                }
            }
            Ok(RxEvent::Disconnected(msg)) => {
                flush_rx_batch(mode, format, &mut pending_rx, pending_ts, true);
                conn.close();
                return Err(OchetosError::coded_msg(ErrorCode::DeviceNotFound, msg));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                flush_rx_batch(mode, format, &mut pending_rx, pending_ts, true);
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break "closed",
        }
    };

    flush_rx_batch(mode, format, &mut pending_rx, pending_ts, true);
    conn.close();
    let mut payload = serde_json::Map::new();
    payload.insert("port".into(), json!(device.id));
    payload.insert("rxBytes".into(), json!(rx_bytes));
    if tx_bytes > 0 {
        payload.insert("txBytes".into(), json!(tx_bytes));
    }
    payload.insert("lines".into(), json!(rx_lines));
    payload.insert("stopReason".into(), json!(stop_reason));
    if mode == OutputMode::Json {
        if !json_output.is_empty() {
            insert_opt(&mut payload, "output", Some(json!(json_output)));
        }
        if json_truncated {
            payload.insert("truncated".into(), json!(true));
        }
    }
    Ok(Value::Object(payload))
}

fn flush_rx_batch(
    mode: OutputMode,
    format: SerialFormat,
    pending: &mut String,
    ts_ms: u64,
    force: bool,
) {
    if mode != OutputMode::Jsonl || pending.is_empty() {
        return;
    }
    let emit_len = if force || pending.len() >= RX_COALESCE_BYTES {
        pending.len()
    } else if matches!(format, SerialFormat::Text)
        && let Some(pos) = pending.rfind('\n')
    {
        pos + 1
    } else {
        return;
    };
    let chunk: String = pending.drain(..emit_len).collect();
    emit_event(
        mode,
        "rx",
        json!({
            "tsMs": ts_ms,
            "data": chunk,
        }),
    );
}

pub fn resolve_serial_port(
    args: &SerialPortArgs,
) -> std::result::Result<SerialDevice, CommandFailure> {
    let devices = DeviceDiscovery::serial()?;
    select_serial_from_list(args.port.as_deref(), args.usb_sn.as_deref(), &devices)
}

pub fn select_serial_from_list(
    port: Option<&str>,
    usb_sn: Option<&str>,
    devices: &[SerialDevice],
) -> std::result::Result<SerialDevice, CommandFailure> {
    let kind = l10n::tr("cli.kind.serial");
    let hint = "--port / --usb-sn";
    let ambiguous = |matches: &[&SerialDevice]| {
        CommandFailure::from_error(OchetosError::coded_args(
            ErrorCode::DeviceAmbiguous,
            "cli.deviceAmbiguous",
            &[&kind, hint],
        ))
        .with_data(json!({
            "candidates": matches
                .iter()
                .map(|d| serial_device_json(d))
                .collect::<Vec<_>>()
        }))
    };
    if let Some(port_id) = port {
        let matched = devices.iter().find(|d| {
            if cfg!(target_os = "windows") {
                d.id.eq_ignore_ascii_case(port_id)
            } else {
                d.id == port_id
            }
        });
        return matched.cloned().ok_or_else(|| {
            CommandFailure::from_error(OchetosError::coded_args(
                ErrorCode::DeviceNotFound,
                "cli.deviceNotFound",
                &[&kind],
            ))
        });
    }
    if let Some(sn) = usb_sn {
        let matched: Vec<&SerialDevice> = devices
            .iter()
            .filter(|d| {
                d.usb_identity
                    .as_ref()
                    .is_some_and(|u| u.serial_number == sn)
            })
            .collect();
        return match matched.as_slice() {
            [one] => Ok((*one).clone()),
            [] => Err(CommandFailure::from_error(OchetosError::coded_args(
                ErrorCode::DeviceNotFound,
                "cli.deviceNotFound",
                &[&kind],
            ))),
            many => Err(ambiguous(many)),
        };
    }
    let usb: Vec<&SerialDevice> = devices.iter().filter(|d| d.is_usb).collect();
    match (usb.as_slice(), devices) {
        ([one], _) => Ok((*one).clone()),
        ([], [one]) => Ok(one.clone()),
        ([], []) => Err(CommandFailure::from_error(OchetosError::coded_args(
            ErrorCode::DeviceNotFound,
            "cli.deviceNotFound",
            &[&kind],
        ))),
        (many, _) if many.len() > 1 => Err(ambiguous(many)),
        (_, all) => {
            let refs: Vec<&SerialDevice> = all.iter().collect();
            Err(ambiguous(&refs))
        }
    }
}

fn build_settings(args: &SerialConfigArgs) -> Result<SerialSettings> {
    let settings = SerialSettings {
        baud: args.baud,
        parity: args.parity.to_core(),
        stop_bits: args.stop_bits,
    };
    settings.validate()?;
    Ok(settings)
}

fn encode_send_payload(
    payload: &SerialSendPayloadArgs,
    line_ending: LineEndingArg,
) -> Result<Vec<u8>> {
    encode_optional_send(
        payload.text.as_deref(),
        payload.hex.as_deref(),
        payload.file.as_deref(),
        line_ending,
    )?
    .ok_or_else(|| OchetosError::coded(ErrorCode::InvalidArgs, "core.serial.invalidPayloadSize"))
}

fn encode_optional_send(
    text: Option<&str>,
    hex: Option<&str>,
    file: Option<&Path>,
    line_ending: LineEndingArg,
) -> Result<Option<Vec<u8>>> {
    if let Some(t) = text {
        let cmd = SerialCommand {
            input: t.to_string(),
            format: SerialFormat::Text,
            line_ending: line_ending.to_core(),
        };
        return cmd.payload().map(Some);
    }
    if let Some(h) = hex {
        let cmd = SerialCommand {
            input: h.to_string(),
            format: SerialFormat::Hex,
            line_ending: line_ending.to_core(),
        };
        return cmd.payload().map(Some);
    }
    if let Some(path) = file {
        let mut bytes = Vec::new();
        std::fs::File::open(path)?
            .take(SerialCommand::MAX_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        bytes.extend_from_slice(line_ending.to_core().bytes());
        if !(1..=SerialCommand::MAX_BYTES).contains(&bytes.len()) {
            return Err(OchetosError::coded(
                ErrorCode::InvalidArgs,
                "core.serial.invalidPayloadSize",
            ));
        }
        return Ok(Some(bytes));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_serial_limit_trims_the_read_and_excludes_later_matches() {
        let mut stop = StopSpec {
            bytes: NonZeroUsize::new(14),
            lines: NonZeroUsize::new(2),
            until: Some("later".into()),
            ..StopSpec::default()
        };
        let (mut bytes, mut lines) = (0, 0);
        let mut window = String::new();
        let (first, reason) = stop.accept(b"one\r\nt", &mut bytes, &mut lines);
        assert_eq!(reason, None);
        assert!(!stop.matches(&mut window, str::from_utf8(first).unwrap()));
        let (last, reason) = stop.accept(b"wo\nlater\n", &mut bytes, &mut lines);
        assert_eq!((last, reason), (&b"wo\n"[..], Some("lines")));
        assert_eq!((bytes, lines), (9, 2));
        assert!(!stop.matches(&mut window, str::from_utf8(last).unwrap()));
        stop.lines = NonZeroUsize::new(4);
        let (last, reason) = stop.accept(b"1\n234\n5", &mut bytes, &mut lines);
        assert_eq!((last, reason), (&b"1\n234"[..], Some("bytes")));
        assert_eq!((bytes, lines), (14, 3));
    }

    #[test]
    fn serial_matches_across_unicode_reads_and_before_window_eviction() {
        let mut stop = StopSpec {
            until: Some("就绪".into()),
            ..StopSpec::default()
        };
        let mut window = String::new();
        assert!(!stop.matches(&mut window, &format!("{}就", "测".repeat(25_000))));
        assert_eq!(window, "就");
        assert!(stop.matches(&mut window, "绪"));
        stop.until = None;
        stop.until_regex = Some(Regex::new("start.*finish").unwrap());
        window.clear();
        assert!(!stop.matches(&mut window, &format!("start{}", "x".repeat(65_530))));
        assert!(stop.matches(&mut window, "finish"));
    }
}
