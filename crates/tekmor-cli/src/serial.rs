use crate::args::{
    LineEndingArg, SerialAction, SerialConfigArgs, SerialPortArgs, SerialSendPayloadArgs,
};
use crate::output::{CommandFailure, OutputMode, emit_event, serial_device_json};
use regex::Regex;
use serde_json::{Value, json};
use std::io::{IsTerminal, Write};
use std::num::NonZeroUsize;
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tekmor_core::cli_support::read_line_cancellable;
use tekmor_core::command_runner::CancelToken;
use tekmor_core::error::{ErrorCode, Result, TekmorError};
use tekmor_core::hardware::{DeviceDiscovery, SerialConnection, SerialDecoder, SerialDevice};
use tekmor_core::l10n;
use tekmor_core::project::SerialSettings;
use tekmor_core::serial_traffic::{SerialCommand, SerialFormat, SerialHexView};

const MAX_JSON_OUTPUT_BYTES: usize = 1024 * 1024;

enum RxEvent {
    Bytes(Vec<u8>),
    Disconnected(String),
}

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

    const fn waits_for_match(&self) -> bool {
        self.until.is_some() || self.until_regex.is_some()
    }
}

pub fn run(
    action: SerialAction,
    mode: OutputMode,
    quiet: bool,
    cancel: &CancelToken,
) -> std::result::Result<(&'static str, Value), CommandFailure> {
    match action {
        SerialAction::List => {
            let ports = DeviceDiscovery::serial()
                .map_err(|e| CommandFailure::from_error(e).with_command("serial.list"))?;
            if mode == OutputMode::Human {
                for p in &ports {
                    println!("{}\t{}", p.id, p.label);
                }
            }
            Ok((
                "serial.list",
                json!({
                    "serial": ports.iter().map(serial_device_json).collect::<Vec<_>>()
                }),
            ))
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
            let device = resolve_serial_port(&port)
                .map_err(|e| CommandFailure::from_error(e).with_command("serial.send"))?;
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
            interactive,
        } => {
            let res = (|| -> Result<Value> {
                let regex = until_regex
                    .as_deref()
                    .map(|pat| {
                        Regex::new(pat).map_err(|_| {
                            TekmorError::coded_args(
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
                    return Err(TekmorError::coded(
                        ErrorCode::InvalidArgs,
                        "cli.missingMonitorStop",
                    ));
                }
                if interactive && !std::io::stdin().is_terminal() {
                    return Err(TekmorError::coded(
                        ErrorCode::InvalidArgs,
                        "cli.interactiveRequiresTty",
                    ));
                }

                let settings = build_settings(&config)?;
                let initial_tx = encode_optional_send(
                    send.as_deref(),
                    send_hex.as_deref(),
                    send_file.as_deref(),
                    line_ending,
                )?;
                let device = resolve_serial_port(&port)?;
                monitor_port(
                    &device,
                    &settings,
                    format.to_core(),
                    timestamp,
                    initial_tx.as_deref(),
                    &stop,
                    interactive,
                    mode,
                    cancel,
                )
            })();
            match res {
                Ok(data) => Ok(("serial.monitor", data)),
                Err(err) => Err(CommandFailure::from_error(err).with_command("serial.monitor")),
            }
        }
    }
}

#[expect(clippy::too_many_arguments)]
fn monitor_port(
    device: &SerialDevice,
    settings: &SerialSettings,
    format: SerialFormat,
    timestamp: bool,
    initial_tx: Option<&[u8]>,
    stop: &StopSpec,
    interactive: bool,
    mode: OutputMode,
    cancel: &CancelToken,
) -> Result<Value> {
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

    let start = Instant::now();
    let mut tx_bytes = 0usize;
    let conn = std::sync::Arc::new(conn);

    if let Some(payload) = initial_tx {
        conn.send(payload)?;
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
                "format": match format {
                    SerialFormat::Text => "text",
                    SerialFormat::Hex => "hex",
                },
                "data": tx_data,
                "bytes": payload.len(),
            }),
        );
    }

    if interactive {
        let tx_conn = conn.clone();
        let tx_cancel = cancel.clone();
        std::thread::Builder::new()
            .name("tekmor-cli-stdin".into())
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
            .map_err(|e| TekmorError::Io(e.to_string()))?;
    }

    let mut decoder = SerialDecoder::new();
    let mut hex_view = SerialHexView::new();
    let mut rx_bytes = 0usize;
    let mut rx_lines = 0usize;
    let mut matched_window = String::new();
    let mut json_output = String::new();
    let mut json_truncated = false;

    let stop_reason = loop {
        if cancel.is_cancelled() {
            conn.close();
            return Err(TekmorError::Cancelled);
        }
        if let Some(limit) = stop.duration
            && start.elapsed() >= limit
        {
            if stop.waits_for_match() {
                conn.close();
                return Err(TekmorError::Timeout {
                    message: tekmor_core::l10n::tr("cli.serialUntilTimeout"),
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
                rx_bytes = rx_bytes.saturating_add(chunk.len());
                rx_lines = rx_lines.saturating_add(
                    chunk
                        .iter()
                        .fold(0usize, |n, &b| n + usize::from(b == b'\n')),
                );
                let decoded_text = decoder.append(&chunk);
                let display = match format {
                    SerialFormat::Text => decoded_text.clone(),
                    SerialFormat::Hex => hex_view.append(&chunk),
                };
                if !display.is_empty() {
                    let ts_ms = start.elapsed().as_millis() as u64;
                    match mode {
                        OutputMode::Jsonl => {
                            emit_event(
                                mode,
                                "rx",
                                json!({
                                    "tsMs": ts_ms,
                                    "format": match format {
                                        SerialFormat::Text => "text",
                                        SerialFormat::Hex => "hex",
                                    },
                                    "data": display,
                                }),
                            );
                        }
                        OutputMode::Json => {
                            if !json_truncated {
                                let remaining =
                                    MAX_JSON_OUTPUT_BYTES.saturating_sub(json_output.len());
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

                if stop.waits_for_match() && !decoded_text.is_empty() {
                    matched_window.push_str(&decoded_text);
                    if matched_window.len() > 64 * 1024 {
                        let keep_from = matched_window.len() - 32 * 1024;
                        let safe = matched_window.ceil_char_boundary(keep_from);
                        matched_window.drain(..safe);
                    }
                    let matched_sub = stop
                        .until
                        .as_deref()
                        .is_some_and(|needle| matched_window.contains(needle));
                    let matched_re = stop
                        .until_regex
                        .as_ref()
                        .is_some_and(|re| re.is_match(&matched_window));
                    if matched_sub || matched_re {
                        break "matched";
                    }
                }
                if let Some(target_lines) = stop.lines
                    && rx_lines >= target_lines.get()
                {
                    break "lines";
                }
                if let Some(target_bytes) = stop.bytes
                    && rx_bytes >= target_bytes.get()
                {
                    break "bytes";
                }
            }
            Ok(RxEvent::Disconnected(msg)) => {
                conn.close();
                return Err(TekmorError::coded_msg(ErrorCode::DeviceNotFound, msg));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break "closed",
        }
    };

    conn.close();
    let mut payload = json!({
        "port": device.id,
        "rxBytes": rx_bytes,
        "txBytes": tx_bytes,
        "lines": rx_lines,
        "stopReason": stop_reason,
    });
    if mode == OutputMode::Json
        && let Some(obj) = payload.as_object_mut()
    {
        obj.insert("output".into(), json!(json_output));
        obj.insert("truncated".into(), json!(json_truncated));
    }
    Ok(payload)
}

pub fn resolve_serial_port(args: &SerialPortArgs) -> Result<SerialDevice> {
    let devices = DeviceDiscovery::serial()?;
    select_serial_from_list(args.port.as_deref(), args.usb_sn.as_deref(), &devices)
}

pub fn select_serial_from_list(
    port: Option<&str>,
    usb_sn: Option<&str>,
    devices: &[SerialDevice],
) -> Result<SerialDevice> {
    let kind = l10n::tr("cli.kind.serial");
    let hint = "--port / --usb-sn";
    if let Some(port_id) = port {
        let matched = devices.iter().find(|d| {
            if cfg!(target_os = "windows") {
                d.id.eq_ignore_ascii_case(port_id)
            } else {
                d.id == port_id
            }
        });
        return matched.cloned().ok_or_else(|| {
            TekmorError::coded_args(ErrorCode::DeviceNotFound, "cli.deviceNotFound", &[&kind])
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
            [] => Err(TekmorError::coded_args(
                ErrorCode::DeviceNotFound,
                "cli.deviceNotFound",
                &[&kind],
            )),
            _ => Err(TekmorError::coded_args(
                ErrorCode::DeviceAmbiguous,
                "cli.deviceAmbiguous",
                &[&kind, hint],
            )),
        };
    }
    let usb: Vec<&SerialDevice> = devices.iter().filter(|d| d.is_usb).collect();
    match (usb.as_slice(), devices) {
        ([one], _) => Ok((*one).clone()),
        ([], [one]) => Ok(one.clone()),
        ([], []) => Err(TekmorError::coded_args(
            ErrorCode::DeviceNotFound,
            "cli.deviceNotFound",
            &[&kind],
        )),
        _ => Err(TekmorError::coded_args(
            ErrorCode::DeviceAmbiguous,
            "cli.deviceAmbiguous",
            &[&kind, hint],
        )),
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
    .ok_or_else(|| TekmorError::coded(ErrorCode::InvalidArgs, "core.serial.invalidPayloadSize"))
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
        let mut bytes = std::fs::read(path)?;
        bytes.extend_from_slice(line_ending.to_core().bytes());
        if !(1..=64 * 1024).contains(&bytes.len()) {
            return Err(TekmorError::coded(
                ErrorCode::InvalidArgs,
                "core.serial.invalidPayloadSize",
            ));
        }
        return Ok(Some(bytes));
    }
    Ok(None)
}
