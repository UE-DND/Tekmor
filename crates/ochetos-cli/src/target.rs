use crate::args::{ConfirmArgs, TargetArgs};
use crate::output::{
    CommandFailure, OutputMode, chip_json, connection_json, connection_probe_sn, dfu_json,
    emit_event, probe_json,
};
use crate::serial::select_serial_from_list;
use ochetos_core::cli_support::read_line_cancellable;
use ochetos_core::command_runner::{CancelToken, ToolLog};
use ochetos_core::cube_cli::{ChipConnection, ChipInformation, CubeCLI, CubeProgrammer};
use ochetos_core::error::{ErrorCode, OchetosError};
use ochetos_core::hardware::{DFUDevice, DeviceDiscovery, STLinkProbe, SerialDevice};
use ochetos_core::l10n;
use ochetos_core::project::{FlashMethod, FlashOptions};
use ochetos_core::stm32_workflow::ConfirmedTarget;
use serde_json::{Value, json};
use std::io::{IsTerminal, Write};

#[derive(Debug, PartialEq, Eq)]
pub enum ConfirmationDecision {
    Confirmed,
    NeedsPrompt,
    NeedsFlag,
    Mismatch,
}

/// Evaluates non-interactive expectation flags and TTY availability before flashing/erasing.
#[must_use]
pub fn evaluate_confirmation(
    chip: &ChipInformation,
    confirm: &ConfirmArgs,
    can_prompt: bool,
) -> ConfirmationDecision {
    let has_expect = confirm.expect_chip_id.is_some()
        || confirm.expect_flash_kib.is_some()
        || confirm.expect_probe_sn.is_some();
    if has_expect {
        let id_ok = confirm.expect_chip_id.is_none_or(|exp| chip.id == exp);
        let flash_ok = confirm
            .expect_flash_kib
            .is_none_or(|exp| chip.flash_bytes.is_some_and(|b| b / 1024 == exp));
        let probe_ok = confirm
            .expect_probe_sn
            .as_deref()
            .is_none_or(|exp| chip.probe_serial_number.as_deref() == Some(exp));
        if !id_ok || !flash_ok || !probe_ok {
            return ConfirmationDecision::Mismatch;
        }
        if confirm.expect_chip_id.is_some() || confirm.yes {
            return ConfirmationDecision::Confirmed;
        }
    }
    if confirm.yes {
        ConfirmationDecision::Confirmed
    } else if can_prompt {
        ConfirmationDecision::NeedsPrompt
    } else {
        ConfirmationDecision::NeedsFlag
    }
}

pub fn resolve_flash_connection(
    hw: &TargetArgs,
) -> std::result::Result<(ChipConnection, FlashMethod), CommandFailure> {
    let probes = DeviceDiscovery::probes()?;
    let dfu = DeviceDiscovery::dfu_devices()?;
    let serial = DeviceDiscovery::serial()?;
    select_flash_connection_from_inventory(hw, &serial, &probes, &dfu)
}

pub fn select_flash_connection_from_inventory(
    hw: &TargetArgs,
    serial: &[SerialDevice],
    probes: &[STLinkProbe],
    dfu: &[DFUDevice],
) -> std::result::Result<(ChipConnection, FlashMethod), CommandFailure> {
    let method = hw.method.map_or_else(
        || {
            if hw.probe_sn.is_some() {
                FlashMethod::Swd
            } else if hw.dfu_sn.is_some() {
                FlashMethod::Dfu
            } else if hw.port.is_some() || hw.usb_sn.is_some() {
                FlashMethod::Uart
            } else if !probes.is_empty() {
                FlashMethod::Swd
            } else if !dfu.is_empty() {
                FlashMethod::Dfu
            } else {
                FlashMethod::Uart
            }
        },
        crate::args::FlashMethodArg::to_core,
    );

    let conn = match method {
        FlashMethod::Swd => ChipConnection::Swd(select_by_serial(
            hw.probe_sn.as_deref(),
            probes,
            |p| p.serial_number.as_deref(),
            probe_json,
            "cli.kind.swd",
            "--probe-sn",
        )?),
        FlashMethod::Dfu => ChipConnection::Dfu(select_by_serial(
            hw.dfu_sn.as_deref(),
            dfu,
            |d| d.serial_number.as_deref(),
            dfu_json,
            "cli.kind.dfu",
            "--dfu-sn",
        )?),
        FlashMethod::Uart => ChipConnection::Uart(select_serial_from_list(
            hw.port.as_deref(),
            hw.usb_sn.as_deref(),
            serial,
        )?),
    };
    Ok((conn, method))
}

fn select_by_serial<T: Clone>(
    sn: Option<&str>,
    items: &[T],
    serial_of: impl Fn(&T) -> Option<&str>,
    to_json: impl Fn(&T) -> Value,
    kind_key: &str,
    hint_flag: &str,
) -> std::result::Result<T, CommandFailure> {
    let kind = l10n::tr(kind_key);
    let candidates = |matches: &[&T]| {
        json!({
            "candidates": matches.iter().map(|item| to_json(item)).collect::<Vec<_>>()
        })
    };
    if let Some(expected) = sn {
        let matched: Vec<&T> = items
            .iter()
            .filter(|item| serial_of(item) == Some(expected))
            .collect();
        return match matched.as_slice() {
            [one] => Ok((*one).clone()),
            [] => Err(CommandFailure::from_error(OchetosError::coded_args(
                ErrorCode::DeviceNotFound,
                "cli.deviceNotFound",
                &[&kind],
            ))),
            many => Err(CommandFailure::from_error(OchetosError::coded_args(
                ErrorCode::DeviceAmbiguous,
                "cli.deviceAmbiguous",
                &[&kind, hint_flag],
            ))
            .with_data(candidates(many))),
        };
    }
    match items {
        [one] => Ok(one.clone()),
        [] => Err(CommandFailure::from_error(OchetosError::coded_args(
            ErrorCode::DeviceNotFound,
            "cli.deviceNotFound",
            &[&kind],
        ))),
        many => Err(CommandFailure::from_error(OchetosError::coded_args(
            ErrorCode::DeviceAmbiguous,
            "cli.deviceAmbiguous",
            &[&kind, hint_flag],
        ))
        .with_data(json!({
            "candidates": many.iter().map(to_json).collect::<Vec<_>>()
        }))),
    }
}

#[expect(clippy::too_many_arguments)]
pub fn identify_and_confirm(
    cli: &CubeCLI,
    connection: &ChipConnection,
    options: &FlashOptions,
    confirm: &ConfirmArgs,
    op_label: &str,
    mode: OutputMode,
    cancel: &CancelToken,
    log: &ToolLog,
) -> std::result::Result<ConfirmedTarget, CommandFailure> {
    let chip =
        CubeProgrammer::new(cli.clone()).identify_target(connection, options, cancel, log)?;
    emit_event(
        mode,
        "chip",
        json!({
            "connection": connection_json(connection),
            "chip": chip_json(&chip, connection_probe_sn(connection)),
        }),
    );

    let can_prompt = mode == OutputMode::Human
        && std::io::stdin().is_terminal()
        && std::io::stderr().is_terminal();
    let chip_payload = || {
        json!({
            "connection": connection_json(connection),
            "chip": chip_json(&chip, connection_probe_sn(connection)),
        })
    };
    match evaluate_confirmation(&chip, confirm, can_prompt) {
        ConfirmationDecision::Confirmed => Ok(ConfirmedTarget {
            connection: connection.clone(),
            chip,
        }),
        ConfirmationDecision::Mismatch => {
            let failure = CommandFailure::from_error(OchetosError::coded(
                ErrorCode::TargetChanged,
                "cli.chipMismatch",
            ));
            Err(if mode == OutputMode::Jsonl {
                failure
            } else {
                failure.with_data(chip_payload())
            })
        }
        ConfirmationDecision::NeedsPrompt => {
            let prompt = l10n::tr_args(
                "cli.confirmPrompt",
                &[op_label, chip.title(), &chip.details()],
            );
            let _ = write!(std::io::stderr(), "{prompt}");
            let _ = std::io::stderr().flush();
            let Some(answer) = read_line_cancellable(cancel)? else {
                return Err(CommandFailure::from_error(OchetosError::Cancelled));
            };
            let norm = answer.trim().to_ascii_lowercase();
            if matches!(norm.as_str(), "y" | "yes") {
                Ok(ConfirmedTarget {
                    connection: connection.clone(),
                    chip,
                })
            } else {
                Err(CommandFailure::from_error(OchetosError::Cancelled))
            }
        }
        ConfirmationDecision::NeedsFlag => {
            let failure = CommandFailure::from_error(OchetosError::coded_args(
                ErrorCode::ConfirmRequired,
                "cli.confirmRequired",
                &[op_label, chip.title(), &chip.details(), &chip.id_label()],
            ));
            Err(if mode == OutputMode::Jsonl {
                failure
            } else {
                failure.with_data(chip_payload())
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ochetos_core::hardware::UsbIdentity;

    fn sample_chip(id: u16, flash_kib: usize, probe_sn: Option<&str>) -> ChipInformation {
        ChipInformation {
            id,
            name: Some("STM32F103".into()),
            flash_bytes: Some(flash_kib * 1024),
            revision: None,
            bootloader: None,
            voltage: None,
            probe_serial_number: probe_sn.map(str::to_string),
        }
    }

    fn usb_serial(id: &str, sn: &str) -> SerialDevice {
        SerialDevice {
            id: id.into(),
            label: id.into(),
            registry_id: 1,
            is_usb: true,
            product_name: Some("USB UART".into()),
            usb_identity: Some(UsbIdentity {
                vendor_id: 0x0483,
                product_id: 0x374B,
                serial_number: sn.into(),
                interface_number: None,
            }),
        }
    }

    #[test]
    fn resolves_single_and_disambiguated_connections_cleanly() {
        let p1 = STLinkProbe {
            id: 1,
            label: "ST-LINK A".into(),
            serial_number: Some("AAA".into()),
        };
        let p2 = STLinkProbe {
            id: 2,
            label: "ST-LINK B".into(),
            serial_number: Some("BBB".into()),
        };
        let err = select_flash_connection_from_inventory(
            &TargetArgs::default(),
            &[],
            &[p1.clone(), p2.clone()],
            &[],
        )
        .unwrap_err();
        assert_eq!(err.error.code(), ErrorCode::DeviceAmbiguous);
        assert_eq!(
            err.partial_data.unwrap()["candidates"]
                .as_array()
                .unwrap()
                .len(),
            2
        );

        let args = TargetArgs {
            probe_sn: Some("BBB".into()),
            ..Default::default()
        };
        let (conn, method) =
            select_flash_connection_from_inventory(&args, &[], &[p1, p2], &[]).unwrap();
        assert_eq!(method, FlashMethod::Swd);
        assert!(
            matches!(conn, ChipConnection::Swd(ref p) if p.serial_number.as_deref() == Some("BBB"))
        );
    }

    #[test]
    fn serial_selection_prefers_unique_usb_and_rejects_ambiguity() {
        let builtin = SerialDevice {
            id: "/dev/cu.debug".into(),
            label: "Debug".into(),
            registry_id: 0,
            is_usb: false,
            product_name: None,
            usb_identity: None,
        };
        let u1 = usb_serial("/dev/cu.usb1", "SN1");
        let u2 = usb_serial("/dev/cu.usb2", "SN2");

        let chosen = select_serial_from_list(None, None, &[builtin.clone(), u1.clone()]).unwrap();
        assert_eq!(chosen.id, u1.id);

        let amb =
            select_serial_from_list(None, None, &[builtin, u1.clone(), u2.clone()]).unwrap_err();
        assert_eq!(amb.error.code(), ErrorCode::DeviceAmbiguous);
        assert_eq!(
            amb.partial_data.unwrap()["candidates"]
                .as_array()
                .unwrap()
                .len(),
            2
        );

        let by_sn = select_serial_from_list(None, Some("SN2"), &[u1, u2]).unwrap();
        assert_eq!(by_sn.id, "/dev/cu.usb2");
    }

    #[test]
    fn confirmation_policy_requires_chip_id_or_yes_and_rejects_mismatch() {
        let chip = sample_chip(0x410, 64, Some("PROBE1"));

        assert_eq!(
            evaluate_confirmation(&chip, &ConfirmArgs::default(), false),
            ConfirmationDecision::NeedsFlag
        );
        assert_eq!(
            evaluate_confirmation(&chip, &ConfirmArgs::default(), true),
            ConfirmationDecision::NeedsPrompt
        );
        assert_eq!(
            evaluate_confirmation(
                &chip,
                &ConfirmArgs {
                    expect_flash_kib: Some(64),
                    ..Default::default()
                },
                false
            ),
            ConfirmationDecision::NeedsFlag
        );
        assert_eq!(
            evaluate_confirmation(
                &chip,
                &ConfirmArgs {
                    expect_chip_id: Some(0x410),
                    expect_flash_kib: Some(64),
                    expect_probe_sn: Some("PROBE1".into()),
                    yes: false,
                },
                false
            ),
            ConfirmationDecision::Confirmed
        );
        assert_eq!(
            evaluate_confirmation(
                &chip,
                &ConfirmArgs {
                    expect_chip_id: Some(0x413),
                    ..Default::default()
                },
                true
            ),
            ConfirmationDecision::Mismatch
        );
        assert_eq!(
            evaluate_confirmation(
                &chip,
                &ConfirmArgs {
                    expect_chip_id: Some(0x410),
                    expect_probe_sn: Some("OTHER".into()),
                    yes: true,
                    ..Default::default()
                },
                true
            ),
            ConfirmationDecision::Mismatch
        );
    }
}
