use crate::{
    components::{target_picker, workbench::WorkbenchView},
    ui,
    workspace::{PendingSafetyAction, Target, Workspace},
};
use gpui_kit::{
    AnyElement, App, Entity, ExternalPaths,
    assets::IconName,
    component::{
        Disableable as _, Sizable as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        menu::{DropdownMenu as _, PopupMenuItem},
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
    let file_label = file
        .as_ref()
        .map_or_else(|| l10n::tr("flash.dropFile"), |p| p.display().to_string());
    let connection = ws.resolve_connection(Target::Flash);
    let details = match &connection {
        Err(error) => Some(error.to_string()),
        Ok((c, _)) => match ws.chip_readings.get(c.id()) {
            Some(tekmor_core::hardware::ChipReadStatus::Ready(chip)) => {
                Some(format!("{} · {}", chip.title(), chip.details()))
            }
            _ => None,
        },
    };
    let actions = h_flex()
        .child(WorkbenchView::console_tools(
            &output,
            tekmor_workbench::layout::ConsolePane::BuildLog,
            cx,
        ))
        .gap(px(5.))
        .items_center()
        .child(
            Button::new("flash-file")
                .small()
                .primary()
                .disabled(ws.busy() || conflict.is_some() || file.is_none() || connection.is_err())
                .label(l10n::tr("action.flashFirmware"))
                .on_click(ui::ws_click(ws_entity, move |w, cx| {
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
                let disabled = w.busy() || conn.is_err() || w.flash_conflict(id).is_some();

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
                .item(ui::menu_item(
                    l10n::tr("action.optionBytesEllipsis"),
                    disabled || ob.is_none(),
                    &owner,
                    move |w, cx| {
                        if let Some(c) = &ob {
                            w.read_option_bytes(c.clone(), cx);
                        }
                    },
                ))
                .item(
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
                        }),
                )
                .item(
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
                    .danger(),
                )
            }),
        );
    let content =
        v_flex()
            .id("flash-page")
            .size_full()
            .on_drop::<ExternalPaths>(move |paths, _, cx| {
                drop_firmware(&drop_owner, Target::Flash, paths, cx);
            })
            .child(h_flex().px(px(12.)).h(px(42.)).items_center().child(
                target_picker::target_picker(ws, Target::Flash, ws_entity, cx),
            ))
            .child(
                h_flex()
                    .px(px(12.))
                    .gap(px(10.))
                    .h(px(42.))
                    .items_center()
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
                    )
                    .child(div().flex_1().truncate().child(file_label)),
            )
            .when_some(conflict.or(details), |d, msg| {
                d.child(div().px(px(12.)).pb(px(8.)).child(ui::caption(msg, cx)))
            })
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
            .child(div().flex_1().overflow_hidden().child(output));
    ui::page(l10n::tr("action.flashFirmware"), actions, content, cx)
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
