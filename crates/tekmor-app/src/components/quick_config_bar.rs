use crate::theme::type_scale;
use crate::ui;
use crate::workspace::Workspace;
use gpui_kit::assets::IconName;
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::separator::Separator;
use gpui_kit::component::{ActiveTheme, Disableable as _, Sizable as _, h_flex};
use gpui_kit::{AnyElement, App, Div, Entity, div, prelude::*, px};
use tekmor_core::l10n;
use tekmor_core::project::{FlashMethod, SwdConnectMode};
use tekmor_core::stm32_workflow::WorkflowAction;
use uuid::Uuid;

const fn flash_method_label(method: FlashMethod) -> &'static str {
    match method {
        FlashMethod::Swd => "SWD",
        FlashMethod::Dfu => "DFU",
        FlashMethod::Uart => "UART",
    }
}

pub const QUICK_CONFIG_HEIGHT: f32 = 32.;

pub fn render_quick_config_bar(
    ws: &Workspace,
    project_id: Uuid,
    ws_entity: &Entity<Workspace>,
    cx: &App,
) -> AnyElement {
    let Some(proj) = ws.project(project_id) else {
        return div().into_any_element();
    };
    let busy = ws.busy();
    let flash_method = proj.prefs.configuration.flash;

    let preset_label = proj
        .prefs
        .configuration
        .cmake
        .configure_preset
        .clone()
        .or_else(|| proj.prefs.configuration.cmake.toolchain_file.clone())
        .unwrap_or_else(|| l10n::tr("quickbar.preset.chooseToolchain"));
    let target_label = proj
        .prefs
        .configuration
        .cmake
        .target
        .clone()
        .unwrap_or_else(|| l10n::tr("quickbar.target.unselected"));

    let presets = proj.presets.clone();
    let current_preset = proj.prefs.configuration.cmake.configure_preset.clone();
    let targets = proj.targets.clone();
    let current_target = proj.prefs.configuration.cmake.target.clone();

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

    let reset_enabled = !busy
        && flash_method == FlashMethod::Swd
        && ws.resolve_project_connection_for(project_id).is_ok();

    let ws_preset = ws_entity.clone();
    let ws_target = ws_entity.clone();
    let ws_method = ws_entity.clone();
    let ws_hw = ws_entity.clone();

    h_flex()
        .w_full()
        .h(px(QUICK_CONFIG_HEIGHT))
        .flex_shrink_0()
        .px(px(10.))
        .items_center()
        .justify_between()
        .gap(px(8.))
        .bg(cx.theme().sidebar)
        .border_b_1()
        .border_color(cx.theme().border)
        .child(
            h_flex()
                .id("quick-options")
                .items_center()
                .gap(px(3.))
                .flex_1()
                .overflow_x_scroll()
                .when(!project_id.is_nil(), |d| {
                    d.child(config_label("quickbar.preset.label", cx))
                        .child(
                            ui::compact_dropdown_button("qb-preset-btn", preset_label)
                                .dropdown_menu(move |mut menu, _, _| {
                                    for preset in &presets {
                                        let p_name = preset.clone();
                                        let is_sel =
                                            current_preset.as_deref() == Some(p_name.as_str());
                                        menu = menu.item(
                                            ui::menu_item(
                                                p_name.clone(),
                                                busy,
                                                &ws_preset,
                                                move |w, cx| {
                                                    w.update_project_prefs(project_id, cx, |p| {
                                                        p.prefs
                                                            .configuration
                                                            .cmake
                                                            .configure_preset =
                                                            Some(p_name.clone());
                                                        p.prefs
                                                            .configuration
                                                            .cmake
                                                            .toolchain_file = None;
                                                        p.targets.clear();
                                                        p.last_artifact = None;
                                                        p.firmware_usage = None;
                                                    });
                                                    w.run_project_workflow(
                                                        project_id,
                                                        WorkflowAction::Reconfigure,
                                                        None,
                                                        None,
                                                        cx,
                                                    );
                                                },
                                            )
                                            .checked(is_sel),
                                        );
                                    }
                                    let owner = ws_preset.clone();
                                    menu.item(
                                        gpui_kit::component::menu::PopupMenuItem::new(l10n::tr(
                                            "quickbar.preset.toolchainSettings",
                                        ))
                                        .disabled(busy)
                                        .on_click(
                                            move |_, _, cx| {
                                                Workspace::choose_path(
                                                    &owner,
                                                    false,
                                                    cx,
                                                    move |w, path, cx| {
                                                        w.choose_toolchain(project_id, path, cx);
                                                    },
                                                );
                                            },
                                        ),
                                    )
                                }),
                        )
                        .child(config_label("quickbar.target.label", cx))
                        .child(
                            ui::compact_dropdown_button("qb-target-btn", target_label)
                                .dropdown_menu(move |mut menu, _, _| {
                                    if targets.is_empty() {
                                        menu = menu.item(ui::menu_item(
                                            l10n::tr("quickbar.target.reload"),
                                            busy,
                                            &ws_target,
                                            move |w, cx| {
                                                w.run_project_workflow(
                                                    project_id,
                                                    WorkflowAction::Inspect,
                                                    None,
                                                    None,
                                                    cx,
                                                );
                                            },
                                        ));
                                    } else {
                                        for target in &targets {
                                            let t_name = target.clone();
                                            let is_sel =
                                                current_target.as_deref() == Some(t_name.as_str());
                                            menu = menu.item(ui::project_pref_item(
                                                t_name.clone(),
                                                is_sel,
                                                busy,
                                                &ws_target,
                                                project_id,
                                                move |p| {
                                                    p.prefs.configuration.cmake.target =
                                                        Some(t_name.clone());
                                                    p.last_artifact = None;
                                                    p.firmware_usage = None;
                                                },
                                            ));
                                        }
                                    }
                                    menu
                                }),
                        )
                        .child(div().mx(px(6.)).h(px(14.)).child(Separator::vertical()))
                })
                .child(config_label("quickbar.flash.label", cx))
                .child(
                    ui::compact_dropdown_button("qb-method-btn", flash_method_label(flash_method))
                        .dropdown_menu(move |mut menu, _, _| {
                            for method in [FlashMethod::Swd, FlashMethod::Dfu, FlashMethod::Uart] {
                                menu = menu.item(ui::project_pref_item(
                                    flash_method_label(method),
                                    flash_method == method,
                                    busy,
                                    &ws_method,
                                    project_id,
                                    move |p| {
                                        p.auto_selection.record_manual_flash_method(method);
                                        p.prefs.configuration.flash = method;
                                    },
                                ));
                            }
                            menu
                        }),
                )
                .child(
                    ui::compact_dropdown_button("qb-hw-btn", hw_label).dropdown_menu(
                        move |mut menu, window, cx| {
                            let w = ws_hw.read(cx);
                            let busy = w.busy();
                            let Some(proj) = w.project(project_id) else {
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
                                        menu = menu.item(ui::project_pref_item(
                                            probe.label.clone(),
                                            selected == Some(pid),
                                            busy,
                                            &ws_hw,
                                            project_id,
                                            move |p| p.prefs.selected_probe_id = Some(pid),
                                        ));
                                    }
                                }
                                FlashMethod::Dfu => {
                                    let selected = proj.prefs.selected_dfu_id;
                                    for dev in &w.dfu_devices {
                                        let did = dev.id;
                                        menu = menu.item(ui::project_pref_item(
                                            dev.label.clone(),
                                            selected == Some(did),
                                            busy,
                                            &ws_hw,
                                            project_id,
                                            move |p| p.prefs.selected_dfu_id = Some(did),
                                        ));
                                    }
                                }
                                FlashMethod::Uart => {
                                    let selected = proj.prefs.selected_flash_port.clone();
                                    for dev in &w.serial_devices {
                                        let did = dev.id.clone();
                                        menu = menu.item(ui::project_pref_item(
                                            dev.label.clone(),
                                            selected.as_deref() == Some(did.as_str()),
                                            busy,
                                            &ws_hw,
                                            project_id,
                                            move |p| {
                                                p.auto_selection
                                                    .record_manual_flash_port(Some(&did));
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
                                                (
                                                    SwdConnectMode::UnderReset,
                                                    "quickbar.swd.modeUnderReset",
                                                ),
                                            ] {
                                                sub = sub.item(ui::project_pref_item(
                                                    l10n::tr(key),
                                                    options.swd_mode == mode,
                                                    busy,
                                                    &owner,
                                                    project_id,
                                                    move |p| {
                                                        p.prefs
                                                            .configuration
                                                            .flash_options
                                                            .swd_mode = mode;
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
                                        ui::connection_rates(
                                            sub, &owner, project_id, swd, selected, busy,
                                        )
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
                                        w.select_section(
                                            crate::preferences::SidebarSection::Devices,
                                            cx,
                                        );
                                    },
                                ))
                        },
                    ),
                ),
        )
        .child(
            h_flex()
                .items_center()
                .gap(px(4.))
                .flex_shrink_0()
                .when(!project_id.is_nil(), |d| {
                    d.child(
                        ui::icon_button(
                            "qb-reload-targets",
                            IconName::RefreshCw,
                            l10n::tr("quickbar.target.reload"),
                        )
                        .xsmall()
                        .disabled(busy)
                        .on_click(ui::ws_click(ws_entity, move |w, cx| {
                            w.run_project_workflow(
                                project_id,
                                WorkflowAction::Inspect,
                                None,
                                None,
                                cx,
                            );
                        })),
                    )
                })
                .when(flash_method == FlashMethod::Swd, |d| {
                    d.child(
                        ui::icon_button(
                            "qb-reset-target",
                            IconName::RotateCcw,
                            l10n::tr("action.resetTarget"),
                        )
                        .xsmall()
                        .disabled(!reset_enabled)
                        .on_click(ui::ws_click(ws_entity, move |w, cx| {
                            w.run_project_workflow(
                                project_id,
                                WorkflowAction::ResetTarget,
                                None,
                                None,
                                cx,
                            );
                        })),
                    )
                }),
        )
        .into_any_element()
}

fn config_label(label: &str, cx: &App) -> Div {
    div()
        .flex_shrink_0()
        .pl(px(5.))
        .text_size(type_scale::CONTROL)
        .text_color(cx.theme().secondary_foreground)
        .child(l10n::tr(label))
}
