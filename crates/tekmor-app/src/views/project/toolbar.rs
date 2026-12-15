use crate::theme::type_scale;
use crate::ui;
use crate::workspace::Workspace;
use gpui_kit::assets::IconName;
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::{ActiveTheme, Disableable as _, Sizable as _, h_flex};
use gpui_kit::{AnyElement, App, Div, Entity, div, prelude::*, px};
use tekmor_core::l10n;
use tekmor_core::stm32_workflow::WorkflowAction;
use uuid::Uuid;

use crate::theme::icon;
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

    let presets = project.presets.clone();
    let current_preset = proj.prefs.configuration.cmake.configure_preset.clone();
    let targets = project.targets.clone();
    let current_target = proj.prefs.configuration.cmake.target.clone();

    let mut actions = h_flex().gap(px(3.)).items_center().flex_shrink_0();
    let ready = !busy && proj.corrupt_prefs_error.is_none();
    let can_flash = ws.can_program(project_id);
    for (key, icon_name, label, tip_key, action, enabled) in [
        (
            "project-build-flash",
            IconName::Play,
            "action.buildAndFlash",
            "help.buildAndFlash",
            WorkflowAction::Run,
            ws.can_build(project_id, true),
        ),
        (
            "project-build",
            IconName::Hammer,
            "action.build",
            "help.buildOnly",
            WorkflowAction::Build,
            ws.can_build(project_id, false),
        ),
    ] {
        actions = actions.child(
            Button::new(key)
                .ghost()
                .icon(icon(icon_name))
                .when(!compact, |b| b.label(l10n::tr(label)))
                .tooltip(l10n::tr(tip_key))
                .disabled(!enabled)
                .on_click(ui::ws_click(ws_entity, move |w, cx| {
                    w.run_workflow(project_id, action.clone(), None, None, cx);
                })),
        );
    }
    let port_occupied = ws.flash_conflict(project_id).is_some();
    let menu_ws = ws_entity.clone();
    let last_artifact = project.last_artifact.clone();
    actions = actions.child(
        ui::icon_button(
            "project-actions-btn",
            IconName::Ellipsis,
            l10n::tr("action.more"),
        )
        .small()
        .dropdown_menu(move |mut menu, _, _| {
            let owner = menu_ws.clone();
            menu = menu.item(
                PopupMenuItem::new(l10n::tr("action.flashFirmwareEllipsis"))
                    .disabled(!ready || port_occupied)
                    .on_click(move |_, _, cx| {
                        Workspace::choose_and_flash_firmware(&owner, project_id, cx);
                    }),
            );
            if let Some(file) = last_artifact.clone() {
                let path = file.clone();
                let export = file.clone();
                menu = menu
                    .item(ui::menu_item(
                        l10n::tr("action.flashLastBuild"),
                        !can_flash,
                        &menu_ws,
                        move |w, cx| {
                            w.request_confirmed_safety_action(
                                project_id,
                                PendingSafetyAction::FlashFile {
                                    file: file.clone(),
                                    standalone: false,
                                },
                                cx,
                            );
                        },
                    ))
                    .item(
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
            l10n::tr("action.inspector"),
        )
        .selected(inspector_visible)
        .toggled(inspector_visible)
        .tooltip(l10n::tr(if inspector_visible {
            "help.hideInspector"
        } else {
            "help.showInspector"
        }))
        .on_click(ui::ws_click(ws_entity, Workspace::toggle_inspector)),
    );
    let ws_preset = ws_entity.clone();
    let ws_target = ws_entity.clone();

    h_flex()
        .id("page-toolbar")
        .test_support()
        .w_full()
        .child(
            div()
                .id("detail-title")
                .test_support()
                .max_w(px(if compact { 78. } else { 140. }))
                .truncate()
                .child(ws.owner_label(Target::Project(project_id))),
        )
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
                .overflow_x_scroll()
                .when(!compact, |d| {
                    d.child(config_label("quickbar.preset.label", cx))
                })
                .child(
                    ui::compact_dropdown_button("qb-preset-btn", preset_label).dropdown_menu(
                        move |mut menu, _, _| {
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
                            let owner = ws_preset.clone();
                            menu.item(
                                gpui_kit::component::menu::PopupMenuItem::new(l10n::tr(
                                    "quickbar.preset.toolchainSettings",
                                ))
                                .disabled(busy)
                                .on_click(move |_, _, cx| {
                                    Workspace::choose_path(
                                        &owner,
                                        false,
                                        cx,
                                        move |w, path, cx| {
                                            w.choose_toolchain(project_id, path, cx);
                                        },
                                    );
                                }),
                            )
                        },
                    ),
                )
                .when(!compact, |d| {
                    d.child(config_label("quickbar.target.label", cx))
                })
                .child(
                    ui::compact_dropdown_button("qb-target-btn", target_label).dropdown_menu(
                        move |mut menu, _, _| {
                            if targets.is_empty() {
                                menu = menu.item(ui::menu_item(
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
                            } else {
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
                            menu
                        },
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
fn config_label(label: &str, cx: &App) -> Div {
    div()
        .flex_shrink_0()
        .pl(px(5.))
        .text_size(type_scale::CONTROL)
        .text_color(cx.theme().secondary_foreground)
        .child(l10n::tr(label))
}
