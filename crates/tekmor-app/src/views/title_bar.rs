use crate::preferences::SidebarSection;
use crate::theme::icon;
use crate::theme::type_scale;
use crate::ui;
use crate::workspace::{PendingSafetyAction, Workspace};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{
    ActiveTheme, Disableable as _, Selectable as _, Sizable as _, TitleBar, h_flex, v_flex,
};
use gpui_kit::{
    App, Entity, FontWeight, IntoElement, TestSupportExt, Window, WindowControlArea, div,
    prelude::*, px,
};
use tekmor_core::l10n;
use tekmor_core::stm32_workflow::{WorkflowAction, WorkflowStage};

pub const TITLE_BAR_HEIGHT: f32 = 52.;

pub fn render_title_bar(
    ws: &Workspace,
    ws_entity: &Entity<Workspace>,
    cx: &App,
) -> impl IntoElement {
    let mut title = match &ws.active_section {
        SidebarSection::Devices if ws.device_flash => l10n::tr("action.flashFirmware"),
        SidebarSection::Devices => l10n::tr("sidebar.devices"),
        SidebarSection::Toolchains => l10n::tr("sidebar.tools"),
        SidebarSection::ToolLog => l10n::tr("toolLog.title"),
        SidebarSection::Settings => l10n::tr("sidebar.settings"),
        SidebarSection::Project(_) => l10n::tr("pane.serial"),
    };
    let project = ws.visible_project();
    let devices = ws.active_section == SidebarSection::Devices;
    let subtitle = if devices
        && !(ws.probes.is_empty() && ws.serial_devices.is_empty() && ws.dfu_devices.is_empty())
    {
        let mut parts = vec![
            l10n::tr_plural("devices.subtitle.serialCount", ws.serial_devices.len()),
            l10n::tr_plural("devices.subtitle.probeCount", ws.probes.len()),
        ];
        if !ws.dfu_devices.is_empty() {
            parts.push(l10n::tr_plural(
                "devices.subtitle.dfuCount",
                ws.dfu_devices.len(),
            ));
        }
        Some(parts.join(" · "))
    } else if let Some(p) = project
        && !p.entry.id.is_nil()
    {
        title = p
            .prefs
            .configuration
            .cmake
            .target
            .clone()
            .unwrap_or_else(|| p.entry.name.clone());
        let path = p.entry.path.parent().unwrap_or(&p.entry.path);
        Some(
            std::env::home_dir()
                .and_then(|home| path.strip_prefix(home).ok())
                .map_or_else(
                    || path.to_path_buf(),
                    |tail| std::path::Path::new("~").join(tail),
                )
                .display()
                .to_string(),
        )
    } else {
        None
    };

    let mut actions = h_flex().items_center().gap(px(5.)).flex_shrink_0();
    if let Some(task) = &ws.active_task {
        actions = actions.child(
            ui::icon_button(
                "title-stop-btn",
                IconName::Square,
                l10n::tr("action.cancelTask"),
            )
            .small()
            .tooltip(l10n::tr("help.cancelTask"))
            .disabled(matches!(
                task.stage,
                Some(WorkflowStage::Writing | WorkflowStage::Erasing)
            ))
            .on_click(ui::ws_click(ws_entity, Workspace::stop_active_task)),
        );
    }
    if ws.active_section == SidebarSection::Toolchains {
        let busy = ws.busy();
        actions = actions
            .when(ws.cube_cli.is_some(), |b| {
                b.child(
                    Button::new("tools-prepare-btn")
                        .primary()
                        .small()
                        .icon(icon(IconName::Download))
                        .label(l10n::tr("tools.action.installMissing"))
                        .tooltip(l10n::tr("help.installMissingTools"))
                        .disabled(busy)
                        .on_click(ui::ws_click(ws_entity, Workspace::prepare_all_tools)),
                )
            })
            .child(
                ui::icon_button(
                    "tools-refresh-btn",
                    IconName::RefreshCw,
                    l10n::tr("help.refreshTools"),
                )
                .disabled(busy)
                .on_click(ui::ws_click(ws_entity, |w, cx| {
                    w.refresh_tool_status(cx);
                    w.refresh_online_bundles(cx);
                })),
            );
    }
    if devices {
        actions = actions.child(
            Button::new("devices-flash")
                .small()
                .primary()
                .label(l10n::tr(if ws.device_flash {
                    "action.viewDevices"
                } else {
                    "action.flashFirmware"
                }))
                .on_click(ui::ws_click(ws_entity, |w, cx| {
                    w.device_flash = !w.device_flash;
                    cx.notify();
                })),
        );
        let owner = ws_entity.clone();
        actions = actions
            .child(
                ui::icon_button(
                    "dev-refresh-btn",
                    IconName::RefreshCw,
                    l10n::tr("help.scanDevices"),
                )
                .on_click(ui::ws_click(ws_entity, |w, _| w.refresh_hardware())),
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
                    let id = w.active_project_id().unwrap_or_default();
                    let conn = w.resolve_project_connection_for(id).ok().map(|(c, _)| c);
                    let disabled = w.busy() || conn.is_none();
                    let swd = matches!(conn, Some(tekmor_core::cube_cli::ChipConnection::Swd(_)));
                    let ob = conn.clone();
                    let dump = owner.clone();
                    menu.item(ui::menu_item(
                        l10n::tr("action.resetTarget"),
                        disabled || !swd,
                        &owner,
                        move |w, cx| {
                            w.run_project_workflow(id, WorkflowAction::ResetTarget, None, None, cx);
                        },
                    ))
                    .item(ui::menu_item(
                        l10n::tr("action.optionBytesEllipsis"),
                        disabled || !swd,
                        &owner,
                        move |w, cx| {
                            if let Some(c) = ob.clone() {
                                w.read_option_bytes(c, cx);
                            }
                        },
                    ))
                    .item(
                        PopupMenuItem::new(l10n::tr("action.backupFlashEllipsis"))
                            .disabled(disabled)
                            .on_click(move |_, _, cx| {
                                if let Some(c) = conn.clone() {
                                    Workspace::choose_destination(
                                        &dump,
                                        "flash-backup.bin",
                                        cx,
                                        move |w, path, cx| {
                                            w.run_project_workflow(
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
    }
    if let Some(p) = project.filter(|p| !p.entry.id.is_nil()) {
        let id = p.entry.id;
        let ready = !ws.busy() && p.corrupt_prefs_error.is_none();
        let connected = ws.resolve_project_connection_for(id).is_ok();
        let build = ready
            && ws
                .tool_status
                .as_ref()
                .is_some_and(|s| s.build_issue.is_none())
            && p.prefs
                .configuration
                .cmake
                .target
                .as_ref()
                .is_some_and(|t| p.targets.contains(t));
        let can_flash = ready
            && connected
            && ws
                .tool_status
                .as_ref()
                .is_some_and(|s| s.programmer_issue.is_none());
        for (key, icon_name, label, tip_key, action, enabled) in [
            (
                "title-flash-btn",
                IconName::Play,
                "action.buildAndFlash",
                "help.buildAndFlash",
                WorkflowAction::Run,
                build && can_flash,
            ),
            (
                "title-build-btn",
                IconName::Hammer,
                "action.build",
                "help.buildOnly",
                WorkflowAction::Build,
                build,
            ),
        ] {
            actions = actions.child(
                Button::new(key)
                    .ghost()
                    .icon(icon(icon_name))
                    .label(l10n::tr(label))
                    .tooltip(l10n::tr(tip_key))
                    .disabled(!enabled)
                    .on_click(ui::ws_click(ws_entity, move |w, cx| {
                        w.run_project_workflow(id, action.clone(), None, None, cx);
                    })),
            );
        }
        let menu_ws = ws_entity.clone();
        let last_artifact = p.last_artifact.clone();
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
                        .disabled(!ready)
                        .on_click(move |_, _, cx| {
                            Workspace::choose_and_flash_firmware(&owner, id, cx);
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
                                    id,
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
                    for (binary, label) in [(true, "action.exportBIN"), (false, "action.exportHEX")]
                    {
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
    }

    div()
        .id("tekmor-title-bar")
        .test_support()
        .flex_shrink_0()
        .w_full()
        .child(
            draggable_title_area()
                .bg(cx.theme().title_bar)
                .border_b_1()
                .border_color(cx.theme().title_bar_border)
                .child(
                    h_flex()
                        .absolute()
                        .inset_0()
                        .items_center()
                        .child(
                            v_flex()
                                .min_w(px(0.))
                                .flex_1()
                                .overflow_hidden()
                                .px(px(18.))
                                .justify_center()
                                .child(
                                    div()
                                        .id("detail-title")
                                        .test_support()
                                        .text_size(type_scale::BODY)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .truncate()
                                        .child(title),
                                )
                                .when_some(subtitle, |d, text| {
                                    d.child(
                                        div()
                                            .text_size(type_scale::CAPTION)
                                            .text_color(cx.theme().muted_foreground)
                                            .truncate()
                                            .child(text),
                                    )
                                }),
                        )
                        .child(div().pr(px(12.)).child(actions)),
                ),
        )
}

pub fn render_window_controls(window: &Window, cx: &App) -> impl IntoElement {
    let controls = window.window_controls();
    let mut buttons = h_flex().h_full().flex_shrink_0();
    if controls.minimize {
        buttons = buttons.child(
            div()
                .id("window-minimize")
                .window_control_area(WindowControlArea::Min)
                .flex()
                .w(px(46.))
                .h_full()
                .items_center()
                .justify_center()
                .text_color(cx.theme().foreground)
                .hover(|style| style.bg(cx.theme().secondary_hover))
                .child(icon(IconName::WindowMinimize)),
        );
    }
    if controls.maximize {
        buttons = buttons.child(
            div()
                .id("window-maximize")
                .window_control_area(WindowControlArea::Max)
                .flex()
                .w(px(46.))
                .h_full()
                .items_center()
                .justify_center()
                .text_color(cx.theme().foreground)
                .hover(|style| style.bg(cx.theme().secondary_hover))
                .child(icon(if window.is_maximized() {
                    IconName::WindowRestore
                } else {
                    IconName::WindowMaximize
                })),
        );
    }
    buttons = buttons.child(
        div()
            .id("window-close")
            .window_control_area(WindowControlArea::Close)
            .flex()
            .w(px(46.))
            .h_full()
            .items_center()
            .justify_center()
            .text_color(cx.theme().foreground)
            .hover(|style| {
                style
                    .bg(cx.theme().danger)
                    .text_color(cx.theme().danger_foreground)
            })
            .child(icon(IconName::WindowClose)),
    );

    h_flex()
        .id("window-controls-bar")
        .w_full()
        .h(px(34.))
        .flex_shrink_0()
        .bg(cx.theme().title_bar)
        .border_b_1()
        .border_color(cx.theme().title_bar_border)
        .child(
            div()
                .window_control_area(WindowControlArea::Drag)
                .flex_1()
                .h_full()
                .flex()
                .items_center()
                .px(px(12.))
                .text_size(type_scale::CAPTION)
                .text_color(cx.theme().muted_foreground)
                .child(l10n::tr("Tekmor")),
        )
        .child(buttons)
}

// Each region needs a stable parent id so TitleBar keeps its own drag state across redraws.
// The sidebar already reserves the window controls' space.
pub(super) fn draggable_title_area() -> TitleBar {
    TitleBar::new()
        .window_controls(false)
        .h(px(TITLE_BAR_HEIGHT))
        .px(px(0.))
        .border_b_0()
}
