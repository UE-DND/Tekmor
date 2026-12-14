use crate::theme::icon;
use crate::theme::type_scale;
use crate::ui;
use crate::workspace::{PendingSafetyAction, Workspace};
use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::separator::Separator;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{
    ActiveTheme, Disableable as _, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::{AnyElement, App, Div, ElementId, Entity, SharedString, div, prelude::*, px};
use tekmor_core::hardware::ChipReadStatus;
use tekmor_core::l10n;
use tekmor_core::project::{CMakeBuildType, FlashMethod, SwdConnectMode};
use tekmor_core::stm32_workflow::WorkflowAction;
use uuid::Uuid;

pub fn render_project_inspector(
    ws: &Workspace,
    project_id: Uuid,
    ws_entity: Entity<Workspace>,
    cx: &App,
) -> AnyElement {
    let Some(proj) = ws.project(project_id) else {
        return div().into_any_element();
    };
    let busy = ws.busy();
    let usage = proj.firmware_usage;
    let cmake = proj.prefs.configuration.cmake.clone();
    let flash_opts = proj.prefs.configuration.flash_options.clone();
    let flash_method = proj.prefs.configuration.flash;

    let selected_conn = ws
        .resolve_project_connection_for(project_id)
        .ok()
        .map(|(c, _)| c);
    let chip_info = selected_conn.as_ref().and_then(|c| {
        ws.chip_readings.get(c.id()).and_then(|s| match s {
            ChipReadStatus::Ready(chip) => Some(chip),
            _ => None,
        })
    });

    v_flex()
        .id("project_inspector-scroll")
        .size_full()
        .overflow_y_scroll()
        .bg(cx.theme().sidebar)
        .border_l_1()
        .border_color(cx.theme().border)
        .p(px(12.))
        .gap(px(12.))
        .when_some(proj.corrupt_prefs_error.clone(), |d, err| {
            d.child(Alert::warning("insp-corrupt-prefs", err).small())
        })
        .child(
            inspector_section("inspector.targetHardware", 6., cx)
                .child(chip_info.map_or_else(
                    || ui::caption(l10n::tr("inspector.noTargetConnected"), cx).into_any_element(),
                    |chip| {
                        v_flex()
                            .gap(px(2.))
                            .text_size(type_scale::CAPTION)
                            .child(div().font_semibold().child(chip.title().to_string()))
                            .child(
                                div()
                                    .text_color(cx.theme().secondary_foreground)
                                    .child(chip.details()),
                            )
                            .into_any_element()
                    },
                ))
                .when_some(selected_conn, |d, conn| {
                    let ws_dump = ws_entity.clone();
                    let conn_ob = conn.clone();
                    d.child(
                        h_flex()
                            .flex_wrap()
                            .gap(px(4.))
                            .child(
                                Button::new("insp-erase-btn")
                                    .danger()
                                    .outline()
                                    .small()
                                    .disabled(busy)
                                    .label(l10n::tr("action.eraseFlashEllipsis"))
                                    .on_click(ui::ws_click(&ws_entity, move |w, cx| {
                                        w.request_confirmed_safety_action(
                                            project_id,
                                            PendingSafetyAction::EraseFlash,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Button::new("insp-dump-btn")
                                    .outline()
                                    .small()
                                    .disabled(busy)
                                    .label(l10n::tr("action.backupFlashEllipsis"))
                                    .on_click(move |_, _, cx| {
                                        let connection = conn.clone();
                                        Workspace::choose_destination(
                                            &ws_dump,
                                            "flash-backup.bin",
                                            cx,
                                            move |w, path, cx| {
                                                w.run_project_workflow(
                                                    project_id,
                                                    WorkflowAction::DumpFlash(path),
                                                    None,
                                                    Some(&connection),
                                                    cx,
                                                );
                                            },
                                        );
                                    }),
                            )
                            .when(flash_method == FlashMethod::Swd, |b| {
                                b.child(
                                    Button::new("insp-ob-btn")
                                        .outline()
                                        .small()
                                        .disabled(busy)
                                        .label(l10n::tr("action.optionBytesEllipsis"))
                                        .on_click(ui::ws_click(&ws_entity, move |w, cx| {
                                            w.read_option_bytes(conn_ob.clone(), cx);
                                        })),
                                )
                            }),
                    )
                }),
        )
        .child(Separator::horizontal())
        .child(
            inspector_section("inspector.firmwareData", 6., cx)
                .when_some(proj.last_artifact.clone(), |d, path| {
                    let name = path
                        .file_name()
                        .unwrap_or(path.as_os_str())
                        .to_string_lossy()
                        .into_owned();
                    d.child(
                        Button::new("reveal-artifact")
                            .link()
                            .small()
                            .max_w_full()
                            .accessibility_label(name.clone())
                            .tooltip(l10n::tr("action.revealELFInFinder"))
                            .on_click(move |_, _, cx| cx.reveal_path(&path))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(type_scale::BODY)
                                    .text_color(cx.theme().info)
                                    .child(name),
                            ),
                    )
                })
                .child(usage.map_or_else(
                    || {
                        ui::caption(
                            l10n::tr(if proj.last_artifact.is_some() {
                                "inspector.capacityUnknown"
                            } else {
                                "inspector.firmwareEmpty"
                            }),
                            cx,
                        )
                        .into_any_element()
                    },
                    |u| {
                        let pct = (u.utilization() * 100.0) as f32;
                        v_flex()
                            .gap(px(4.))
                            .child(div().text_size(type_scale::CAPTION).child(format!(
                                "{:.1} KiB / {} KiB ({pct:.1}%)",
                                u.flash_bytes as f64 / 1024.0,
                                u.flash_capacity / 1024
                            )))
                            .child(
                                Progress::new("insp-flash-usage")
                                    .value(pct)
                                    .xsmall()
                                    .accessibility_label(l10n::tr("inspector.flashLoad")),
                            )
                            .into_any_element()
                    },
                ))
                .child({
                    let ws_flash = ws_entity.clone();
                    Button::new("insp-flash-file-btn")
                        .outline()
                        .small()
                        .icon(icon(IconName::Upload))
                        .label(l10n::tr("action.flashFirmwareEllipsis"))
                        .disabled(busy)
                        .on_click(move |_, _, cx| {
                            Workspace::choose_and_flash_firmware(&ws_flash, project_id, cx);
                        })
                }),
        )
        .when(
            !project_id.is_nil() && cmake.configure_preset.is_none(),
            |d| {
                let current_bt = cmake.build_type;
                let ws_bt = ws_entity.clone();
                d.child(Separator::horizontal()).child(
                    inspector_section("inspector.buildType", 8., cx)
                        .child(
                            inspector_popup_button("insp-build-type", current_bt.as_str())
                                .disabled(busy)
                                .dropdown_menu(move |mut menu, _, _| {
                                    for &bt in &CMakeBuildType::ALL {
                                        menu = menu.item(ui::project_pref_item(
                                            bt.as_str(),
                                            current_bt == bt,
                                            busy,
                                            &ws_bt,
                                            project_id,
                                            move |p| {
                                                p.prefs.configuration.cmake.build_type = bt;
                                                p.last_artifact = None;
                                                p.targets.clear();
                                            },
                                        ));
                                    }
                                    menu
                                }),
                        )
                        .child(
                            Button::new("insp-reconf-btn")
                                .outline()
                                .small()
                                .w_full()
                                .disabled(busy)
                                .label(l10n::tr("action.reconfigureCMake"))
                                .on_click(ui::ws_click(&ws_entity, move |w, cx| {
                                    w.run_project_workflow(
                                        project_id,
                                        WorkflowAction::Reconfigure,
                                        None,
                                        None,
                                        cx,
                                    );
                                })),
                        ),
                )
            },
        )
        .when(flash_method == FlashMethod::Swd, |d| {
            let modes = [SwdConnectMode::Normal, SwdConnectMode::UnderReset];
            let selected_mode = modes
                .iter()
                .position(|&m| m == flash_opts.swd_mode)
                .unwrap_or(0);
            let ws_mode = ws_entity.clone();
            d.child(Separator::horizontal()).child(
                inspector_section("quickbar.swd.mode", 6., cx).child(
                    TabBar::new("insp-swd-mode-seg")
                        .segmented()
                        .small()
                        .w_full()
                        .selected_index(selected_mode)
                        .child(
                            Tab::new()
                                .flex_1()
                                .disabled(busy)
                                .label(l10n::tr("quickbar.swd.modeNormal")),
                        )
                        .child(
                            Tab::new()
                                .flex_1()
                                .disabled(busy)
                                .label(l10n::tr("quickbar.swd.modeUnderReset")),
                        )
                        .on_click(move |&idx, _, cx| {
                            if !busy && let Some(&mode) = modes.get(idx) {
                                ws_mode.update(cx, |w, cx| {
                                    w.update_project_prefs(project_id, cx, |p| {
                                        p.prefs.configuration.flash_options.swd_mode = mode;
                                    });
                                });
                            }
                        }),
                ),
            )
        })
        .when(flash_method != FlashMethod::Dfu, |d| {
            let swd = flash_method == FlashMethod::Swd;
            let selected = if swd {
                flash_opts.swd_frequency_khz
            } else {
                Some(flash_opts.uart_baud_rate)
            };
            d.child(Separator::horizontal())
                .child(section_title(
                    if swd {
                        "quickbar.swd.frequency"
                    } else {
                        "quickbar.uart.flashBaud"
                    },
                    cx,
                ))
                .child(
                    inspector_popup_button(
                        "connection-rate",
                        ui::connection_rate_label(swd, selected),
                    )
                    .disabled(busy)
                    .dropdown_menu(move |menu, _, _| {
                        ui::connection_rates(menu, &ws_entity, project_id, swd, selected, busy)
                    }),
                )
        })
        .into_any_element()
}

fn inspector_section(title_key: &str, gap: f32, cx: &App) -> Div {
    v_flex().gap(px(gap)).child(section_title(title_key, cx))
}

fn inspector_popup_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    Button::new(id)
        .outline()
        .small()
        .w_full()
        .justify_between()
        .label(label)
        .dropdown_caret(true)
}

fn section_title(key: &str, cx: &App) -> Div {
    div()
        .text_size(type_scale::CONTROL)
        .font_semibold()
        .text_color(cx.theme().foreground)
        .child(l10n::tr(key))
}
