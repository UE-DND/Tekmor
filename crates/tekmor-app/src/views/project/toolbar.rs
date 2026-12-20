use crate::preferences::Page;
use crate::theme::icon;
use crate::ui;
use crate::workspace::Workspace;
use gpui_kit::assets::IconName;
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::{ActiveTheme, Disableable as _, Sizable as _, h_flex};
use gpui_kit::{AnyElement, App, Entity, div, prelude::*, px};
use tekmor_core::l10n;
use tekmor_core::project::CMakeBuildType;
use tekmor_core::stm32_workflow::WorkflowAction;
use uuid::Uuid;

use crate::workspace::{PendingSafetyAction, Target};
use gpui_kit::TestSupportExt;
use gpui_kit::component::{
    Selectable as _,
    button::{Button, ButtonVariants as _},
    menu::PopupMenuItem,
};
pub fn render_toolbar(
    ws: &Workspace,
    compact: bool,
    project_id: Uuid,
    ws_entity: &Entity<Workspace>,
    cx: &App,
) -> AnyElement {
    let Some(project) = ws.project(project_id) else {
        return div().into_any_element();
    };
    let proj = &project.state;
    let busy = ws.busy();

    let cmake = &proj.prefs.configuration.cmake;
    let preset_label = cmake.configure_preset.clone().unwrap_or_else(|| {
        cmake.toolchain_file.as_deref().map_or_else(
            || l10n::tr("quickbar.preset.chooseToolchain"),
            |toolchain| {
                let name = std::path::Path::new(toolchain)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or(toolchain);
                if cmake.build_type == CMakeBuildType::Debug {
                    name.to_owned()
                } else {
                    format!("{name} · {}", cmake.build_type.as_str())
                }
            },
        )
    });
    let target_missing = cmake.target.is_none();
    let target_label = cmake
        .target
        .clone()
        .unwrap_or_else(|| l10n::tr("quickbar.target.select"));

    let presets = project.presets.clone();
    let current_preset = cmake.configure_preset.clone();
    let current_build_type = cmake.build_type;
    let targets = project.targets.clone();
    let current_target = cmake.target.clone();
    let build_tools_issue = ws
        .tool_status
        .as_ref()
        .is_some_and(|status| status.build_issue.is_some());

    let mut actions = h_flex().gap(px(3.)).items_center().flex_shrink_0();
    let ready = !busy && proj.corrupt_prefs_error.is_none();
    let can_flash = ws.can_program(project_id);
    let can_run = ws.can_build(project_id, true);
    let port_occupied = ws.flash_conflict(project_id).is_some();
    let conflict_clickable = port_occupied && !busy;
    actions = actions.child(
        Button::new("project-build-flash")
            .ghost()
            .icon(icon(IconName::Play))
            .label(l10n::tr("action.buildAndFlash"))
            .text_color(if can_run {
                cx.theme().primary
            } else {
                cx.theme().primary.opacity(0.4)
            })
            .tooltip(l10n::tr("help.buildAndFlash"))
            .disabled(!can_run && !conflict_clickable)
            .when(!can_run, |button| button.opacity(0.5).cursor_not_allowed())
            .on_click(ui::ws_click(ws_entity, move |w, cx| {
                if w.report_flash_conflict(project_id, cx) {
                    return;
                }
                w.run_workflow(project_id, WorkflowAction::Run, None, None, cx);
            })),
    );
    let can_build = ws.can_build(project_id, false);
    actions = actions.child(
        Button::new("project-build")
            .ghost()
            .icon(icon(IconName::Hammer))
            .when(!compact, |button| button.label(l10n::tr("action.build")))
            .tooltip(l10n::tr("help.buildOnly"))
            .disabled(!can_build)
            .on_click(ui::ws_click(ws_entity, move |w, cx| {
                w.run_workflow(project_id, WorkflowAction::Build, None, None, cx);
            })),
    );
    let menu_ws = ws_entity.clone();
    let last_artifact = project.last_artifact.clone();
    actions = actions.child(
        ui::icon_button(
            "project-actions-btn",
            IconName::Ellipsis,
            l10n::tr("action.more"),
        )
        .small()
        .dropdown_menu(move |mut menu, _, _cx| {
            let owner = menu_ws.clone();
            let flash_label = l10n::tr("action.flashFirmwareEllipsis");
            let flash_item = if port_occupied && ready {
                let label = flash_label.clone();
                PopupMenuItem::element(move |_, cx| {
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .cursor_not_allowed()
                        .child(label.clone())
                })
                .accessibility_label(flash_label)
                .on_click(move |_, _, cx| {
                    owner.update(cx, |w, cx| {
                        w.report_flash_conflict(project_id, cx);
                    });
                })
            } else {
                PopupMenuItem::new(flash_label)
                    .disabled(!ready)
                    .on_click(move |_, _, cx| {
                        Workspace::choose_and_flash_firmware(&owner, project_id, cx);
                    })
            };
            menu = menu.item(flash_item);
            if let Some(file) = last_artifact.clone() {
                let path = file.clone();
                let export = file.clone();
                let last_build_label = l10n::tr("action.flashLastBuild");
                let last_build_item = if port_occupied && ready {
                    let label = last_build_label.clone();
                    PopupMenuItem::element(move |_, cx| {
                        div()
                            .text_color(cx.theme().muted_foreground)
                            .cursor_not_allowed()
                            .child(label.clone())
                    })
                    .accessibility_label(last_build_label)
                    .on_click({
                        let owner = menu_ws.clone();
                        move |_, _, cx| {
                            owner.update(cx, |w, cx| {
                                w.report_flash_conflict(project_id, cx);
                            });
                        }
                    })
                } else {
                    ui::menu_item(last_build_label, !can_flash, &menu_ws, move |w, cx| {
                        w.request_confirmed_safety_action(
                            project_id,
                            PendingSafetyAction::FlashFile {
                                file: file.clone(),
                                standalone: false,
                            },
                            cx,
                        );
                    })
                };
                menu = menu.item(last_build_item).item(
                    PopupMenuItem::new(l10n::tr("action.revealELFInFinder"))
                        .on_click(move |_, _, cx| cx.reveal_path(&path)),
                );
                for (binary, label) in [(true, "action.exportBIN"), (false, "action.exportHEX")] {
                    let owner = menu_ws.clone();
                    let source = export.clone();
                    menu = menu.item(
                        PopupMenuItem::new(l10n::tr(label))
                            .disabled(!ready)
                            .on_click(move |_, _, cx| {
                                Workspace::export_artifact(&owner, source.clone(), binary, cx);
                            }),
                    );
                }
            }
            menu
        }),
    );
    let inspector_visible = ws.store.data().inspector_visible;
    actions = actions.child(
        ui::icon_button(
            "toggle-inspector-btn",
            IconName::PanelRight,
            l10n::tr(if inspector_visible {
                "help.hideInspector"
            } else {
                "help.showInspector"
            }),
        )
        .selected(inspector_visible)
        .toggled(inspector_visible)
        .accessibility_label(l10n::tr("action.inspector"))
        .on_click(ui::ws_click(ws_entity, Workspace::toggle_inspector)),
    );
    let ws_preset = ws_entity.clone();
    let ws_target = ws_entity.clone();

    h_flex()
        .id("page-toolbar")
        .test_support()
        .w_full()
        .h(px(44.))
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
                .min_w(px(0.))
                .overflow_hidden()
                .child(
                    div().min_w(px(0.)).flex_shrink(1.).child(
                        ui::config_menu_button(
                            "qb-preset-btn",
                            l10n::tr("quickbar.preset.label"),
                            preset_label,
                            false,
                            cx,
                        )
                        .dropdown_menu(move |mut menu, window, cx| {
                            menu = menu
                                .accessibility_label(l10n::tr("quickbar.preset.label"))
                                .item(PopupMenuItem::label(l10n::tr("quickbar.preset.picker")));
                            let owner = ws_preset.clone();
                            menu = menu.item(
                                PopupMenuItem::new(l10n::tr("quickbar.preset.useToolchain"))
                                    .disabled(busy)
                                    .checked(current_preset.is_none())
                                    .on_click(move |_, _, cx| {
                                        owner.update(cx, |w, cx| {
                                            w.update_target_prefs(project_id, cx, |p| {
                                                p.prefs.configuration.cmake.configure_preset = None;
                                            });
                                        });
                                    }),
                            );
                            for preset in &presets {
                                let p_name = preset.clone();
                                let is_sel = current_preset.as_deref() == Some(p_name.as_str());
                                menu = menu.item(
                                    ui::menu_item(
                                        p_name.clone(),
                                        busy,
                                        &ws_preset,
                                        move |w, cx| {
                                            w.update_target_prefs(project_id, cx, |p| {
                                                p.prefs.configuration.cmake.configure_preset =
                                                    Some(p_name.clone());
                                                p.prefs.configuration.cmake.toolchain_file = None;
                                            });
                                            w.run_workflow(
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
                            if current_preset.is_none() {
                                let ws_build_type = ws_preset.clone();
                                menu = menu.separator().submenu(
                                    l10n::tr("inspector.buildType"),
                                    window,
                                    cx,
                                    move |mut build_menu, _, _| {
                                        for &build_type in &CMakeBuildType::ALL {
                                            build_menu = build_menu.item(ui::target_pref_item(
                                                build_type.as_str(),
                                                current_build_type == build_type,
                                                busy,
                                                &ws_build_type,
                                                project_id,
                                                move |p| {
                                                    p.prefs.configuration.cmake.build_type =
                                                        build_type;
                                                },
                                            ));
                                        }
                                        build_menu
                                    },
                                );
                                let owner = ws_preset.clone();
                                menu = menu.item(
                                    PopupMenuItem::new(l10n::tr(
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
                                );
                            }
                            menu
                        }),
                    ),
                )
                .child(
                    div().min_w(px(0.)).flex_shrink(1.).child(
                        ui::config_menu_button(
                            "qb-target-btn",
                            l10n::tr("quickbar.target.label"),
                            target_label,
                            target_missing,
                            cx,
                        )
                        .dropdown_menu(move |mut menu, _, _| {
                            menu = menu.accessibility_label(l10n::tr("quickbar.target.label"));
                            if targets.is_empty() {
                                menu = menu.item(PopupMenuItem::label(l10n::tr(
                                    "quickbar.target.notLoaded",
                                )));
                            } else {
                                menu = menu
                                    .item(PopupMenuItem::label(l10n::tr("quickbar.target.picker")));
                                if current_target.is_none() {
                                    menu = menu.item(ui::target_pref_item(
                                        l10n::tr("quickbar.target.unselected"),
                                        true,
                                        busy,
                                        &ws_target,
                                        project_id,
                                        |p| {
                                            p.prefs.configuration.cmake.target = None;
                                        },
                                    ));
                                }
                                for target in &targets {
                                    let t_name = target.clone();
                                    let is_sel = current_target.as_deref() == Some(t_name.as_str());
                                    menu = menu.item(ui::target_pref_item(
                                        t_name.clone(),
                                        is_sel,
                                        busy,
                                        &ws_target,
                                        project_id,
                                        move |p| {
                                            p.prefs.configuration.cmake.target =
                                                Some(t_name.clone());
                                        },
                                    ));
                                }
                            }
                            let owner = ws_target.clone();
                            menu = menu.separator().item(ui::menu_item(
                                l10n::tr("quickbar.target.reload"),
                                busy,
                                &ws_target,
                                move |w, cx| {
                                    w.run_workflow(
                                        project_id,
                                        WorkflowAction::Inspect,
                                        None,
                                        None,
                                        cx,
                                    );
                                },
                            ));
                            if build_tools_issue {
                                menu = menu.item(
                                    PopupMenuItem::new(l10n::tr("action.openTools")).on_click(
                                        move |_, _, cx| {
                                            owner.update(cx, |w, cx| {
                                                w.navigate(Page::Toolchains, cx);
                                            });
                                        },
                                    ),
                                );
                            }
                            menu
                        }),
                    ),
                ),
        )
        .child(crate::components::target_picker::target_picker(
            ws,
            Target::Project(project_id),
            ws_entity,
            cx,
        ))
        .child(actions)
        .into_any_element()
}
