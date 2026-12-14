use crate::preferences::SidebarSection;
use crate::theme::icon;
use crate::theme::type_scale;
use crate::ui;
use crate::workspace::{PendingSafetyAction, Workspace};
use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::Button;
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme, Disableable as _, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::{AnyElement, App, Div, Entity, div, prelude::*, px};
use tekmor_core::cube_cli::ChipConnection;
use tekmor_core::hardware::ChipReadStatus;
use tekmor_core::l10n;
use tekmor_core::project::FlashMethod;
use uuid::Uuid;

const DEVICES_MAX_WIDTH: f32 = 780.;

fn select_swd_probe(w: &mut Workspace, project_id: Uuid, probe_id: u64) {
    if let Some(p) = w.projects.iter_mut().find(|p| p.entry.id == project_id) {
        p.auto_selection
            .record_manual_flash_method(FlashMethod::Swd);
        p.prefs.configuration.flash = FlashMethod::Swd;
        p.prefs.selected_probe_id = Some(probe_id);
        w.persist_project_prefs(project_id);
    }
}

#[expect(clippy::too_many_arguments)]
fn flash_device_row(
    prefix: &'static str,
    dev_id: u64,
    label: String,
    serial: Option<String>,
    can_id: bool,
    is_selected: bool,
    reading: Option<&ChipReadStatus>,
    active_pid: Option<Uuid>,
    busy: bool,
    conn: ChipConnection,
    use_label_key: &'static str,
    more: Option<AnyElement>,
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
        .when_some(active_pid, |b, proj_id| {
            b.child(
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
                    w.update_project_prefs(proj_id, cx, |p| {
                        p.auto_selection.record_manual_flash_method(method);
                        p.prefs.configuration.flash = method;
                        if method == FlashMethod::Swd {
                            p.prefs.selected_probe_id = Some(dev_id);
                        } else {
                            p.prefs.selected_dfu_id = Some(dev_id);
                        }
                    });
                    w.select_section(SidebarSection::Project(proj_id), cx);
                })),
            )
        })
        .when_some(more, ParentElement::child);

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
    let active_pid = ws.active_project_id().or(Some(Uuid::nil()));
    let active_proj = active_pid.and_then(|id| ws.project(id));

    let probe_rows = ws
        .probes
        .iter()
        .map(|probe| {
            let pid = probe.id;
            let conn = ChipConnection::Swd(probe.clone());
            let can_id = probe.can_identify(&ws.probes);
            let is_selected = active_proj.is_some_and(|p| {
                p.prefs.configuration.flash == FlashMethod::Swd
                    && p.prefs.selected_probe_id == Some(pid)
            });
            let ws_menu = ws_entity.clone();
            let more = ui::icon_button(
                ("probe-more", pid),
                IconName::Ellipsis,
                l10n::tr("action.more"),
            )
            .small()
            .disabled(busy || !can_id)
            .dropdown_menu(move |menu, _, _| {
                let c_ob = conn.clone();
                menu.item(ui::menu_item(
                    l10n::tr("action.optionBytesEllipsis"),
                    busy || !can_id,
                    &ws_menu,
                    move |w, cx| w.read_option_bytes(c_ob.clone(), cx),
                ))
                .separator()
                .item(
                    ui::menu_item(
                        l10n::tr("action.eraseFlashEllipsis"),
                        busy || !can_id,
                        &ws_menu,
                        move |w, cx| {
                            let Some(id) = active_pid else { return };
                            select_swd_probe(w, id, pid);
                            w.request_confirmed_safety_action(
                                id,
                                PendingSafetyAction::EraseFlash,
                                cx,
                            );
                        },
                    )
                    .danger(),
                )
            })
            .into_any_element();

            flash_device_row(
                "probe",
                pid,
                probe.label.clone(),
                probe.serial_number.clone(),
                can_id,
                is_selected,
                ws.chip_readings.get(pid),
                active_pid,
                busy,
                ChipConnection::Swd(probe.clone()),
                "devices.action.useProbeForFlashing",
                Some(more),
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
            let is_selected = active_proj.is_some_and(|p| {
                p.prefs.configuration.flash == FlashMethod::Dfu
                    && p.prefs.selected_dfu_id == Some(did)
            });
            flash_device_row(
                "dfu",
                did,
                dfu.label.clone(),
                dfu.serial_number.clone(),
                can_id,
                is_selected,
                ws.chip_readings.get(did),
                active_pid,
                busy,
                ChipConnection::Dfu(dfu.clone()),
                "devices.action.useDFUForFlashing",
                None,
                ws_entity,
                FlashMethod::Dfu,
                cx,
            )
        })
        .collect();

    let serial_rows = ws
        .serial_devices
        .iter()
        .enumerate()
        .map(|(ix, dev)| {
            let port_id = dev.id.clone();
            let sub = dev.product_name.clone().unwrap_or_else(|| dev.id.clone());
            let is_listening = active_proj.is_some_and(|p| {
                p.serial.is_connected() && p.serial.active_port.as_deref() == Some(port_id.as_str())
            });
            let is_monitor_port = active_proj.is_some_and(|p| {
                p.prefs.selected_monitor_port.as_deref() == Some(port_id.as_str())
            });
            let is_flash_port = active_proj.is_some_and(|p| {
                p.prefs.configuration.flash == FlashMethod::Uart
                    && p.prefs.selected_flash_port.as_deref() == Some(port_id.as_str())
            });

            let mut tags = Vec::new();
            if is_listening {
                tags.push(
                    ui::outline_tag(Tag::success(), l10n::tr("devices.status.monitoring"))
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

            let actions =
                h_flex()
                    .items_center()
                    .gap(px(6.))
                    .when_some(active_pid, |b, proj_id| {
                        let p1 = port_id.clone();
                        let p2 = port_id;
                        b.child(
                            Button::new(("dev-open-mon", ix))
                                .disabled(busy)
                                .outline()
                                .small()
                                .label(l10n::tr("devices.action.useForMonitor"))
                                .on_click(ui::ws_click(ws_entity, move |w, cx| {
                                    w.update_project_prefs(proj_id, cx, |p| {
                                        if p.serial.is_connected()
                                            && p.serial.active_port.as_ref() != Some(&p1)
                                        {
                                            p.serial.disconnect();
                                        }
                                        p.auto_selection.record_manual_monitor_port(Some(&p1));
                                        p.prefs.selected_monitor_port = Some(p1.clone());
                                    });
                                    w.show_pane(tekmor_workbench::layout::ConsolePane::Serial, cx);
                                    w.select_section(SidebarSection::Project(proj_id), cx);
                                })),
                        )
                        .child(
                            Button::new(("dev-use-flash", ix))
                                .disabled(busy)
                                .outline()
                                .small()
                                .label(l10n::tr("devices.action.useForFlashing"))
                                .on_click(ui::ws_click(ws_entity, move |w, cx| {
                                    w.update_project_prefs(proj_id, cx, |p| {
                                        p.auto_selection
                                            .record_manual_flash_method(FlashMethod::Uart);
                                        p.auto_selection.record_manual_flash_port(Some(&p2));
                                        p.prefs.configuration.flash = FlashMethod::Uart;
                                        p.prefs.selected_flash_port = Some(p2.clone());
                                    });
                                    w.select_section(SidebarSection::Project(proj_id), cx);
                                })),
                        )
                    });

            ui::titled_row(
                ("serial-dev", ix as u64),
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

    ui::page_scroll("devices-scroll", None, DEVICES_MAX_WIDTH, 20., cx, |d| {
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
    })
    .px(px(24.))
    .py(px(18.))
    .into_any_element()
}

fn device_section(
    title: &str,
    empty: &str,
    symbol: IconName,
    rows: Vec<AnyElement>,
    cx: &App,
) -> Div {
    v_flex()
        .w_full()
        .flex_shrink_0()
        .text_color(cx.theme().secondary_foreground)
        .child(
            div()
                .text_size(type_scale::BODY)
                .font_semibold()
                .pb(px(8.))
                .border_b_1()
                .border_color(cx.theme().border)
                .child(l10n::tr(title)),
        )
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
