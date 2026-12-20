use crate::{
    components::{target_picker, workbench::WorkbenchView},
    theme::{icon, mono_font_family, type_scale},
    ui,
    workspace::{PendingSafetyAction, Target, Workspace},
};
use gpui_kit::{
    AnyElement, App, Entity, ExternalPaths, TestSupportExt as _,
    assets::IconName,
    component::{
        ActiveTheme, Disableable as _, Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        menu::{DropdownMenu as _, PopupMenuItem},
        separator::Separator,
        v_flex,
    },
    div,
    prelude::*,
    px,
};
use tekmor_core::{l10n, stm32_workflow::WorkflowAction};
pub fn render(
    ws: &Workspace,
    ws_entity: &Entity<Workspace>,
    output: Entity<WorkbenchView>,
    cx: &App,
) -> AnyElement {
    let owner = ws_entity.clone();
    let file_owner = owner.clone();
    let drop_owner = owner.clone();
    let conflict = ws.flash_conflict(Target::Flash);
    let occupied = ws
        .flash
        .state
        .prefs
        .selected_flash_port
        .clone()
        .filter(|port| conflict.is_some() && ws.monitor_owner(port).is_some());
    let file = ws.flash.file.clone();
    let has_file = file.is_some();
    let file_label = file
        .as_ref()
        .map_or_else(|| l10n::tr("flash.dropFile"), |p| p.display().to_string());
    let connection = ws.resolve_connection(Target::Flash);
    let has_conflict = conflict.is_some();
    let actions = h_flex()
        .gap(px(6.))
        .items_center()
        .min_w(px(0.))
        .flex_shrink(1.)
        .child(target_picker::target_picker(
            ws,
            Target::Flash,
            ws_entity,
            cx,
        ))
        .when_some(occupied, |d, port| {
            d.child(
                Button::new("flash-monitor-owner")
                    .small()
                    .ghost()
                    .label(l10n::tr("devices.action.goToSession"))
                    .on_click(ui::ws_click(ws_entity, move |w, cx| {
                        w.open_monitor(&port, cx);
                    })),
            )
        })
        .child(div().h(px(12.)).child(Separator::vertical()))
        .child(WorkbenchView::console_tools(
            &output,
            tekmor_workbench::layout::ConsolePane::BuildLog,
            cx,
        ))
        .child(
            Button::new("flash-file")
                .small()
                .primary()
                .disabled(ws.busy() || file.is_none() || connection.is_err())
                .when(has_conflict, |button| {
                    button.opacity(0.5).cursor_not_allowed()
                })
                .label(l10n::tr("action.flashFirmware"))
                .on_click(ui::ws_click(ws_entity, move |w, cx| {
                    if w.report_flash_conflict(Target::Flash, cx) {
                        return;
                    }
                    if let Some(file) = file.clone() {
                        w.request_confirmed_safety_action(
                            Target::Flash,
                            PendingSafetyAction::FlashFile {
                                file,
                                standalone: true,
                            },
                            cx,
                        );
                    }
                })),
        )
        .child(
            ui::icon_button(
                "devices-actions",
                IconName::Ellipsis,
                l10n::tr("action.more"),
            )
            .w(px(44.))
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, cx| {
                let w = owner.read(cx);
                let id = Target::Flash;
                let conn = w.resolve_connection(id).map(|(c, _)| c);
                let conflict = w.flash_conflict(id).is_some();
                let disabled = w.busy() || conn.is_err() || conflict;
                let conflict_clickable = conflict && !w.busy() && conn.is_ok();
                let conflict_item = |label: String| {
                    let owner = owner.clone();
                    let render_label = label.clone();
                    PopupMenuItem::element(move |_, cx| {
                        div()
                            .text_color(cx.theme().muted_foreground)
                            .cursor_not_allowed()
                            .child(render_label.clone())
                    })
                    .accessibility_label(label)
                    .on_click(move |_, _, cx| {
                        owner.update(cx, |w, cx| {
                            w.report_flash_conflict(id, cx);
                        });
                    })
                };

                let ob = if let Ok(c @ tekmor_core::cube_cli::ChipConnection::Swd(_)) = &conn {
                    Some(c.clone())
                } else {
                    None
                };
                let dump = owner.clone();
                menu.item(ui::menu_item(
                    l10n::tr("action.resetTarget"),
                    !w.can_reset_flash(),
                    &owner,
                    move |w, cx| {
                        w.run_workflow(id, WorkflowAction::ResetTarget, None, None, cx);
                    },
                ))
                .item(if conflict_clickable {
                    conflict_item(l10n::tr("action.optionBytesEllipsis"))
                } else {
                    ui::menu_item(
                        l10n::tr("action.optionBytesEllipsis"),
                        disabled || ob.is_none(),
                        &owner,
                        move |w, cx| {
                            if let Some(c) = &ob {
                                w.read_option_bytes(c.clone(), cx);
                            }
                        },
                    )
                })
                .item(if conflict_clickable {
                    conflict_item(l10n::tr("action.backupFlashEllipsis"))
                } else {
                    PopupMenuItem::new(l10n::tr("action.backupFlashEllipsis"))
                        .disabled(disabled)
                        .on_click(move |_, _, cx| {
                            if let Ok(c) = &conn {
                                let c = c.clone();
                                Workspace::choose_destination(
                                    &dump,
                                    "flash-backup.bin",
                                    cx,
                                    move |w, path, cx| {
                                        w.run_workflow(
                                            id,
                                            WorkflowAction::DumpFlash(path),
                                            None,
                                            Some(&c),
                                            cx,
                                        );
                                    },
                                );
                            }
                        })
                })
                .item(if conflict_clickable {
                    conflict_item(l10n::tr("action.eraseFlashEllipsis"))
                } else {
                    ui::menu_item(
                        l10n::tr("action.eraseFlashEllipsis"),
                        disabled,
                        &owner,
                        move |w, cx| {
                            w.request_confirmed_safety_action(
                                id,
                                PendingSafetyAction::EraseFlash,
                                cx,
                            );
                        },
                    )
                    .danger()
                })
            }),
        );
    let content = v_flex()
        .size_full()
        .child(div().flex_1().overflow_hidden().child(output))
        .child(
            h_flex()
                .h(px(42.))
                .px(px(14.))
                .gap(px(10.))
                .items_center()
                .flex_shrink_0()
                .bg(cx.theme().background)
                .border_t_1()
                .border_color(cx.theme().border)
                .child(
                    h_flex()
                        .min_w(px(0.))
                        .flex_1()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            icon(IconName::Upload)
                                .size(px(14.))
                                .text_color(if has_file {
                                    cx.theme().primary
                                } else {
                                    cx.theme().muted_foreground
                                }),
                        )
                        .child(
                            div()
                                .min_w(px(0.))
                                .flex_1()
                                .truncate()
                                .when(has_file, |d| {
                                    d.font_family(mono_font_family())
                                        .text_size(type_scale::CAPTION)
                                        .text_color(cx.theme().foreground)
                                })
                                .when(!has_file, |d| {
                                    d.text_size(type_scale::BODY)
                                        .text_color(cx.theme().muted_foreground)
                                })
                                .child(file_label),
                        ),
                )
                .child(
                    h_flex()
                        .gap(px(6.))
                        .items_center()
                        .when(has_file, |d| {
                            d.child(
                                ui::icon_button(
                                    "clear-file",
                                    IconName::Close,
                                    l10n::tr("flash.clearFile"),
                                )
                                .small()
                                .on_click(ui::ws_click(
                                    ws_entity,
                                    |w, cx| {
                                        w.clear_firmware(cx);
                                    },
                                )),
                            )
                        })
                        .child(
                            Button::new("choose-file")
                                .small()
                                .outline()
                                .label(l10n::tr("flash.selectFile"))
                                .on_click(move |_, _, cx| {
                                    Workspace::choose_path(
                                        &file_owner,
                                        false,
                                        cx,
                                        Workspace::select_firmware,
                                    );
                                }),
                        ),
                ),
        );

    let drop_overlay = div()
        .id("flash-drop-overlay")
        .test_support()
        .absolute()
        .inset_0()
        .p(px(10.))
        .invisible()
        .drag_over::<ExternalPaths>(|style, _, _, _| style.visible())
        .on_drop::<ExternalPaths>(move |paths, _, cx| {
            drop_firmware(&drop_owner, Target::Flash, paths, cx);
        })
        .child(
            div()
                .size_full()
                .rounded(px(8.))
                .border_2()
                .border_dashed()
                .border_color(cx.theme().primary)
                .bg(cx.theme().background.opacity(0.92))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    v_flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            icon(IconName::Upload)
                                .size(px(28.))
                                .text_color(cx.theme().primary),
                        )
                        .child(
                            div()
                                .text_size(type_scale::HEADING)
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .text_color(cx.theme().foreground)
                                .child(l10n::tr("flash.dropOverlayTitle")),
                        )
                        .child(
                            div()
                                .text_size(type_scale::BODY)
                                .text_color(cx.theme().muted_foreground)
                                .child(l10n::tr("flash.dropOverlaySubtitle")),
                        ),
                ),
        );

    div()
        .id("flash-page")
        .test_support()
        .size_full()
        .relative()
        .child(ui::page(
            l10n::tr("action.flashFirmware"),
            actions,
            content,
            cx,
        ))
        .child(drop_overlay)
        .into_any_element()
}

pub(super) fn drop_firmware(
    ws_drop: &Entity<Workspace>,
    pid: Target,
    paths: &ExternalPaths,
    cx: &mut gpui_kit::App,
) {
    if let Some(first) = paths.0.iter().find(|p| {
        p.extension().is_some_and(|e| {
            e.eq_ignore_ascii_case("elf")
                || e.eq_ignore_ascii_case("axf")
                || e.eq_ignore_ascii_case("out")
                || e.eq_ignore_ascii_case("hex")
                || e.eq_ignore_ascii_case("bin")
        })
    }) {
        let file = first.clone();
        ws_drop.update(cx, |w, cx| {
            if pid == Target::Flash {
                return w.select_firmware(file, cx);
            }
            w.request_confirmed_safety_action(
                pid,
                PendingSafetyAction::FlashFile {
                    file,
                    standalone: true,
                },
                cx,
            );
        });
    }
}

/// Reset is a maintenance action on the selected standalone target.
pub(super) fn bind_actions(root: gpui_kit::Div, ws: &Entity<Workspace>) -> gpui_kit::Div {
    let owner = ws.clone();
    root.on_action(move |_: &crate::workspace::commands::ResetTarget, _, cx| {
        owner.update(cx, |w, cx| {
            if w.can_reset_flash() {
                w.run_workflow(Target::Flash, WorkflowAction::ResetTarget, None, None, cx);
            }
        });
    })
}
