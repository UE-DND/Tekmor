use crate::ui;
use crate::workspace::Workspace;
use gpui_kit::component::h_flex;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::{AnyElement, App, Entity, div, prelude::*, px};
use ochetos_core::l10n;
use ochetos_core::project::{FlashMethod, SwdConnectMode};

const fn flash_method_label(method: FlashMethod) -> &'static str {
    match method {
        FlashMethod::Swd => "SWD",
        FlashMethod::Dfu => "DFU",
        FlashMethod::Uart => "UART",
    }
}

pub fn target_picker(
    ws: &Workspace,
    target: crate::workspace::Target,
    ws_entity: &Entity<Workspace>,
    cx: &App,
) -> AnyElement {
    let Some(proj) = ws.target(target) else {
        return div().into_any_element();
    };
    let busy = ws.busy();
    let flash_method = proj.prefs.configuration.flash;
    let ws_method = ws_entity.clone();
    let ws_hw = ws_entity.clone();

    let hw_label = match flash_method {
        FlashMethod::Swd => proj
            .prefs
            .selected_probe_id
            .and_then(|id| ws.probes.iter().find(|p| p.id == id))
            .map_or_else(|| l10n::tr("issue.noSTLink"), |p| p.label.clone()),
        FlashMethod::Dfu => proj
            .prefs
            .selected_dfu_id
            .and_then(|id| ws.dfu_devices.iter().find(|d| d.id == id))
            .map_or_else(|| l10n::tr("issue.noDFU"), |d| d.label.clone()),
        FlashMethod::Uart => proj
            .prefs
            .selected_flash_port
            .as_ref()
            .and_then(|id| ws.serial_devices.iter().find(|d| &d.id == id))
            .map_or_else(
                || {
                    l10n::tr(if ws.serial_devices.is_empty() {
                        "issue.noSerialPort"
                    } else {
                        "quickbar.selectFlashPort"
                    })
                },
                |d| d.label.clone(),
            ),
    };
    h_flex()
        .min_w(px(0.))
        .flex_shrink(1.)
        .items_center()
        .gap(px(3.))
        .child(
            div().min_w(px(0.)).flex_shrink(1.).child(
                ui::config_menu_button(
                    "qb-method-btn",
                    l10n::tr("quickbar.flash.label"),
                    flash_method_label(flash_method),
                    false,
                    cx,
                )
                .dropdown_menu(move |mut menu, _, _| {
                    menu = menu
                        .accessibility_label(l10n::tr("quickbar.flash.label"))
                        .item(PopupMenuItem::label(l10n::tr("quickbar.flash.picker")));
                    for method in [FlashMethod::Swd, FlashMethod::Dfu, FlashMethod::Uart] {
                        menu = menu.item(ui::target_pref_item(
                            flash_method_label(method),
                            flash_method == method,
                            busy,
                            &ws_method,
                            target,
                            move |p| {
                                p.auto_selection.record_manual_flash_method(method);
                                p.prefs.configuration.flash = method;
                            },
                        ));
                    }
                    menu
                }),
            ),
        )
        .child(div().min_w(px(0.)).flex_shrink(1.).child(
            ui::compact_dropdown_button("qb-hw-btn", hw_label).dropdown_menu(
                move |mut menu, window, cx| {
                    let w = ws_hw.read(cx);
                    let busy = w.busy();
                    let Some(proj) = w.target(target) else {
                        return menu;
                    };
                    let method = proj.prefs.configuration.flash;
                    let empty = match method {
                        FlashMethod::Swd => w.probes.is_empty(),
                        FlashMethod::Dfu => w.dfu_devices.is_empty(),
                        FlashMethod::Uart => w.serial_devices.is_empty(),
                    };
                    if empty {
                        menu = menu.label(l10n::tr(match method {
                            FlashMethod::Swd => "issue.noSTLink",
                            FlashMethod::Dfu => "issue.noDFU",
                            FlashMethod::Uart => "issue.noSerialPort",
                        }));
                    }
                    let options = proj.prefs.configuration.flash_options.clone();
                    match method {
                        FlashMethod::Swd => {
                            let selected = proj.prefs.selected_probe_id;
                            for probe in &w.probes {
                                let pid = probe.id;
                                menu = menu.item(ui::target_pref_item(
                                    probe.label.clone(),
                                    selected == Some(pid),
                                    busy,
                                    &ws_hw,
                                    target,
                                    move |p| p.prefs.selected_probe_id = Some(pid),
                                ));
                            }
                        }
                        FlashMethod::Dfu => {
                            let selected = proj.prefs.selected_dfu_id;
                            for dev in &w.dfu_devices {
                                let did = dev.id;
                                menu = menu.item(ui::target_pref_item(
                                    dev.label.clone(),
                                    selected == Some(did),
                                    busy,
                                    &ws_hw,
                                    target,
                                    move |p| p.prefs.selected_dfu_id = Some(did),
                                ));
                            }
                        }
                        FlashMethod::Uart => {
                            let selected = proj.prefs.selected_flash_port.clone();
                            for dev in &w.serial_devices {
                                let did = dev.id.clone();
                                menu = menu.item(ui::target_pref_item(
                                    dev.label.clone(),
                                    selected.as_deref() == Some(did.as_str()),
                                    busy,
                                    &ws_hw,
                                    target,
                                    move |p| {
                                        p.auto_selection.record_manual_flash_port(Some(&did));
                                        p.prefs.selected_flash_port = Some(did.clone());
                                    },
                                ));
                            }
                        }
                    }
                    if method != FlashMethod::Dfu {
                        let swd = method == FlashMethod::Swd;
                        menu = menu.separator();
                        if swd {
                            let owner = ws_hw.clone();
                            menu = menu.submenu(
                                l10n::tr("quickbar.swd.mode"),
                                window,
                                cx,
                                move |mut sub, _, _| {
                                    for (mode, key) in [
                                        (SwdConnectMode::Normal, "quickbar.swd.modeNormal"),
                                        (SwdConnectMode::UnderReset, "quickbar.swd.modeUnderReset"),
                                    ] {
                                        sub = sub.item(ui::target_pref_item(
                                            l10n::tr(key),
                                            options.swd_mode == mode,
                                            busy,
                                            &owner,
                                            target,
                                            move |p| {
                                                p.prefs.configuration.flash_options.swd_mode = mode;
                                            },
                                        ));
                                    }
                                    sub
                                },
                            );
                        }
                        let owner = ws_hw.clone();
                        let selected = if swd {
                            options.swd_frequency_khz
                        } else {
                            Some(options.uart_baud_rate)
                        };
                        menu = menu.submenu(
                            l10n::tr(if swd {
                                "quickbar.swd.frequency"
                            } else {
                                "quickbar.uart.flashBaud"
                            }),
                            window,
                            cx,
                            move |sub, _, _| {
                                ui::connection_rates(sub, &owner, target, swd, selected, busy)
                            },
                        );
                    }
                    menu.separator()
                        .item(ui::menu_item(
                            l10n::tr("action.refreshDevices"),
                            false,
                            &ws_hw,
                            |w, _| w.refresh_hardware(),
                        ))
                        .item(ui::menu_item(
                            l10n::tr("help.openDevices"),
                            false,
                            &ws_hw,
                            |w, cx| {
                                w.navigate(crate::preferences::Page::Devices, cx);
                            },
                        ))
                },
            ),
        ))
        .into_any_element()
}
