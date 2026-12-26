use crate::preferences::Page;
use crate::theme::icon;
use crate::theme::type_scale;
use crate::ui;
use crate::workspace::{Target, Workspace};
use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::Button;

use gpui_kit::component::tag::Tag;
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex};
use gpui_kit::{AnyElement, App, Div, Entity, div, prelude::*, px};
use ochetos_core::cube_cli::ChipConnection;
use ochetos_core::hardware::ChipReadStatus;
use ochetos_core::l10n;
use ochetos_core::project::FlashMethod;

#[expect(clippy::too_many_arguments)]
fn flash_device_row(
    prefix: &'static str,
    dev_id: u64,
    label: String,
    serial: Option<String>,
    can_id: bool,
    is_selected: bool,
    reading: Option<&ChipReadStatus>,

    busy: bool,
    conn: ChipConnection,
    use_label_key: &'static str,

    ws_entity: &Entity<Workspace>,
    method: FlashMethod,
    cx: &App,
) -> AnyElement {
    let mut tags = Vec::new();
    if is_selected {
        tags.push(
            ui::outline_tag(Tag::info(), l10n::tr("devices.status.selectedProbe"))
                .into_any_element(),
        );
    }
    if !can_id {
        tags.push(
            ui::outline_tag(Tag::warning(), l10n::tr("devices.status.ambiguousProbe"))
                .into_any_element(),
        );
    }
    let detail = reading.map(|status| match status {
        ChipReadStatus::Ready(chip) => format!("{} — {}", chip.title(), chip.details()),
        ChipReadStatus::Reading => l10n::tr("devices.readingChip"),
        ChipReadStatus::NeedsTool(msg) | ChipReadStatus::Failed(msg) => msg.clone(),
    });
    let actions = h_flex()
        .items_center()
        .gap(px(6.))
        .child(
            Button::new((
                if prefix == "probe" {
                    "read-probe"
                } else {
                    "read-dfu"
                },
                dev_id,
            ))
            .outline()
            .small()
            .disabled(busy || !can_id)
            .label(l10n::tr("devices.action.readChip"))
            .on_click(ui::ws_click(ws_entity, move |w, cx| {
                w.read_chip_info(conn.clone(), cx);
            })),
        )
        .child(
            ui::choice_button(
                (
                    if prefix == "probe" {
                        "sel-probe"
                    } else {
                        "sel-dfu"
                    },
                    dev_id,
                ),
                is_selected,
                l10n::tr(use_label_key),
            )
            .disabled(busy)
            .on_click(ui::ws_click(ws_entity, move |w, cx| {
                w.update_target_prefs(Target::Flash, cx, |p| {
                    p.auto_selection.record_manual_flash_method(method);
                    p.prefs.configuration.flash = method;
                    if method == FlashMethod::Swd {
                        p.prefs.selected_probe_id = Some(dev_id);
                    } else {
                        p.prefs.selected_dfu_id = Some(dev_id);
                    }
                });
                w.navigate(Page::Flash, cx);
            })),
        );

    ui::titled_row(
        (prefix, dev_id),
        label,
        tags,
        serial.unwrap_or_else(|| format!("ID {dev_id}")),
        detail,
        actions,
        cx,
    )
    .into_any_element()
}

pub fn render_devices(ws: &Workspace, ws_entity: &Entity<Workspace>, cx: &App) -> AnyElement {
    let busy = ws.busy();
    let flash = &ws.flash.state.prefs;
    let probe_rows = ws
        .probes
        .iter()
        .map(|probe| {
            let pid = probe.id;

            let can_id = probe.can_identify(&ws.probes);
            let is_selected = flash.configuration.flash == FlashMethod::Swd
                && flash.selected_probe_id == Some(pid);
            flash_device_row(
                "probe",
                pid,
                probe.label.clone(),
                probe.serial_number.clone(),
                can_id,
                is_selected,
                ws.chip_readings.get(pid),
                busy,
                ChipConnection::Swd(probe.clone()),
                "devices.action.useProbeForFlashing",
                ws_entity,
                FlashMethod::Swd,
                cx,
            )
        })
        .collect();

    let dfu_rows = ws
        .dfu_devices
        .iter()
        .map(|dfu| {
            let did = dfu.id;
            let can_id = dfu.can_identify(&ws.dfu_devices);
            let is_selected =
                flash.configuration.flash == FlashMethod::Dfu && flash.selected_dfu_id == Some(did);
            flash_device_row(
                "dfu",
                did,
                dfu.label.clone(),
                dfu.serial_number.clone(),
                can_id,
                is_selected,
                ws.chip_readings.get(did),
                busy,
                ChipConnection::Dfu(dfu.clone()),
                "devices.action.useDFUForFlashing",
                ws_entity,
                FlashMethod::Dfu,
                cx,
            )
        })
        .collect();

    let serial_rows = ws
        .serial_devices
        .iter()
        .map(|dev| {
            let port_id = dev.id.clone();
            let sub = dev.product_name.clone().unwrap_or_else(|| dev.id.clone());
            let monitor = ws.monitor_owner(&port_id);
            let is_monitor_port =
                ws.serial.state.prefs.selected_monitor_port.as_ref() == Some(&port_id);
            let is_flash_port = flash.configuration.flash == FlashMethod::Uart
                && flash.selected_flash_port.as_deref() == Some(port_id.as_str());

            let mut tags = Vec::new();
            if let Some(id) = monitor {
                tags.push(
                    ui::outline_tag(
                        Tag::success(),
                        format!(
                            "{} · {}",
                            l10n::tr("devices.status.monitoring"),
                            ws.owner_label(id)
                        ),
                    )
                    .into_any_element(),
                );
            } else if is_monitor_port {
                tags.push(
                    ui::outline_tag(Tag::info(), l10n::tr("devices.status.monitorPort"))
                        .into_any_element(),
                );
            }
            if is_flash_port {
                tags.push(
                    ui::outline_tag(Tag::secondary(), l10n::tr("devices.status.flashPort"))
                        .into_any_element(),
                );
            }

            let actions = h_flex().items_center().gap(px(6.)).map(|b| {
                let p1 = port_id.clone();
                let p2 = port_id;
                b.child(
                    Button::new("dev-open-mon")
                        .disabled(busy && monitor.is_none())
                        .outline()
                        .small()
                        .label(l10n::tr(if monitor.is_some() {
                            "devices.action.goToSession"
                        } else {
                            "devices.action.useForMonitor"
                        }))
                        .on_click(ui::ws_click(ws_entity, move |w, cx| {
                            w.open_monitor(&p1, cx);
                        })),
                )
                .child(
                    Button::new("dev-use-flash")
                        .disabled(busy)
                        .outline()
                        .small()
                        .label(l10n::tr("devices.action.useForFlashing"))
                        .on_click(ui::ws_click(ws_entity, move |w, cx| {
                            w.update_target_prefs(Target::Flash, cx, |p| {
                                p.auto_selection
                                    .record_manual_flash_method(FlashMethod::Uart);
                                p.auto_selection.record_manual_flash_port(Some(&p2));
                                p.prefs.configuration.flash = FlashMethod::Uart;
                                p.prefs.selected_flash_port = Some(p2.clone());
                            });
                            w.navigate(Page::Flash, cx);
                        })),
                )
            });

            ui::titled_row(
                format!("serial-dev-{}", dev.id),
                dev.label.clone(),
                tags,
                sub,
                None,
                actions,
                cx,
            )
            .into_any_element()
        })
        .collect();

    let refresh = ui::icon_button(
        "dev-refresh-btn",
        IconName::RefreshCw,
        l10n::tr("help.scanDevices"),
    )
    .on_click(ui::ws_click(ws_entity, |w, _| w.refresh_hardware()));
    let owner = ws_entity.clone();
    let body = div()
        .id("devices-root")
        .size_full()
        .on_drop::<gpui_kit::ExternalPaths>(move |paths, _, cx| {
            super::flash::drop_firmware(&owner, Target::Flash, paths, cx);
        })
        .child(ui::list_page("devices-scroll", cx, |d| {
            d.child(device_section(
                "devices.section.usbSerial",
                "devices.empty.serialGeneric",
                IconName::Unlink,
                serial_rows,
                cx,
            ))
            .when(ws.probes.len() > 1, |d| {
                d.child(
                    Alert::warning(
                        "devices-multi-probe-warn",
                        l10n::tr("devices.warning.multipleProbes"),
                    )
                    .small(),
                )
            })
            .child(device_section(
                "devices.section.stlink",
                "devices.empty.stlink",
                IconName::ZapOff,
                probe_rows,
                cx,
            ))
            .when(ws.dfu_devices.len() > 1, |d| {
                d.child(
                    Alert::warning(
                        "devices-multi-dfu-warn",
                        l10n::tr("devices.warning.multipleDFU"),
                    )
                    .small(),
                )
            })
            .child(device_section(
                "devices.section.dfu",
                "devices.empty.dfu",
                IconName::Cpu,
                dfu_rows,
                cx,
            ))
        }));
    let mut counts = Vec::new();
    if !(ws.serial_devices.is_empty() && ws.probes.is_empty() && ws.dfu_devices.is_empty()) {
        counts.push(l10n::tr_plural(
            "devices.subtitle.serialCount",
            ws.serial_devices.len(),
        ));
        counts.push(l10n::tr_plural(
            "devices.subtitle.probeCount",
            ws.probes.len(),
        ));
        if !ws.dfu_devices.is_empty() {
            counts.push(l10n::tr_plural(
                "devices.subtitle.dfuCount",
                ws.dfu_devices.len(),
            ));
        }
    }
    ui::page(
        l10n::tr("sidebar.devices"),
        h_flex()
            .gap(px(8.))
            .items_center()
            .child(ui::caption(counts.join(" · "), cx))
            .child(refresh),
        body,
        cx,
    )
}

fn device_section(
    title: &str,
    empty: &str,
    symbol: IconName,
    rows: Vec<AnyElement>,
    cx: &App,
) -> Div {
    ui::list_section(title, cx)
        .when(rows.is_empty(), |d| {
            d.child(
                h_flex()
                    .min_h(px(46.))
                    .py(px(10.))
                    .gap(px(12.))
                    .items_center()
                    .child(icon(symbol).size(px(16.)))
                    .child(
                        div()
                            .flex_1()
                            .text_size(type_scale::CONTROL)
                            .child(l10n::tr(empty)),
                    ),
            )
        })
        .children(rows)
}
