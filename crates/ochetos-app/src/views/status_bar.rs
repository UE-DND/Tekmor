use crate::preferences::Page;
use crate::theme::{icon, inline_status_dot, mono_font_family};
use crate::ui;
use crate::workspace::Workspace;
use crate::workspace::output::ConsoleKind;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::separator::Separator;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::status_bar::StatusBar;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{ActiveTheme, Disableable as _, Selectable as _, Sizable as _, h_flex};
use gpui_kit::{AnyElement, App, Entity, div, prelude::*, px};
use ochetos_core::l10n;
use ochetos_core::project::FlashMethod;
use ochetos_core::stm32_workflow::WorkflowStage;
use ochetos_core::updater::{UpdateAvailability, UpdateStatus};
use ochetos_workbench::layout::ConsolePane;

/// Height reserved for the workspace status bar at the bottom of the window.
pub const STATUS_BAR_HEIGHT: f32 = 30.;

pub fn render_status_bar(ws: &Workspace, owner: &Entity<Workspace>, cx: &App) -> AnyElement {
    let target = ws.active_target();
    let selected = target.and_then(|id| ws.target(id));
    let monitor = target.and_then(|id| ws.monitor(id));
    let tab = if ws.active_page == Page::Toolchains {
        Some(&ws.tool_log)
    } else {
        ConsoleKind::from_pane(ws.active_pane()).and_then(|kind| ws.console_tab(kind, target))
    };
    let (label, status_color) = ws.active_task.as_ref().map_or_else(
        || {
            selected.map_or_else(
                || (l10n::tr("status.ready"), cx.theme().success),
                |p| {
                    let key = if ws.active_pane() == ConsolePane::Serial {
                        if monitor.is_some_and(|m| m.session.is_connected()) {
                            "accessibility.connected"
                        } else if ws.serial_devices.is_empty() {
                            "statusBar.guidance.connectSerial"
                        } else if ws
                            .serial_devices
                            .iter()
                            .any(|d| Some(&d.id) == p.prefs.selected_monitor_port.as_ref())
                        {
                            "statusBar.guidance.startListening"
                        } else {
                            "statusBar.guidance.selectMonitor"
                        }
                    } else if ws.visible_project().is_some()
                        && ws
                            .tool_status
                            .as_ref()
                            .is_none_or(|s| s.build_issue.is_some())
                    {
                        "statusBar.guidance.installBuildTools"
                    } else if target.is_some_and(|id| ws.resolve_connection(id).is_err()) {
                        match p.prefs.configuration.flash {
                            FlashMethod::Swd => "statusBar.guidance.connectProbe",
                            FlashMethod::Dfu => "statusBar.guidance.connectDFU",
                            FlashMethod::Uart => "statusBar.guidance.connectSerial",
                        }
                    } else if ws
                        .tool_status
                        .as_ref()
                        .is_none_or(|s| s.programmer_issue.is_some())
                    {
                        "statusBar.guidance.installProgrammer"
                    } else if matches!(ws.active_page, Page::Project(_))
                        && p.prefs.configuration.cmake.target.is_none()
                    {
                        "statusBar.guidance.selectTarget"
                    } else {
                        "status.ready"
                    };
                    let color = if key.starts_with("statusBar.guidance.") {
                        cx.theme().warning
                    } else {
                        cx.theme().success
                    };
                    (l10n::tr(key), color)
                },
            )
        },
        |task| {
            let label = match &task.stage {
                Some(WorkflowStage::ListingPresets) => l10n::tr("status.listingPresets"),
                Some(WorkflowStage::Configuring) => l10n::tr("status.configuringCMake"),
                Some(WorkflowStage::Building(t)) => l10n::tr_args("status.building", &[t]),
                Some(WorkflowStage::CheckingFirmware) => l10n::tr("status.checkingFirmware"),
                Some(WorkflowStage::ReadingChip) => l10n::tr("status.readingChip"),
                Some(WorkflowStage::ReadingFlash) => l10n::tr("status.readingFlash"),
                Some(WorkflowStage::Writing) => l10n::tr("status.writingAndVerifying"),
                Some(WorkflowStage::Resetting | WorkflowStage::ResettingTarget) => {
                    l10n::tr("status.resettingTarget")
                }
                Some(WorkflowStage::StartingApplication) => l10n::tr("status.startApplication"),
                Some(WorkflowStage::Erasing) => l10n::tr("status.erasingFlash"),
                None => task.label.clone(),
            };
            let label = if let Some(target) = task.owner {
                format!("{} · {label}", ws.owner_label(target))
            } else {
                label
            };
            (label, cx.theme().info)
        },
    );
    let update = match (&ws.updater.status, &ws.updater.availability) {
        (
            UpdateStatus::Downloading {
                received,
                expected: Some(total),
            },
            _,
        ) if *total > 0 => Some(format!("{}%", received.saturating_mul(100) / total)),
        (
            _,
            Some(
                UpdateAvailability::Downloadable { version, .. }
                | UpdateAvailability::Announcement { version, .. },
            ),
        ) => Some(l10n::tr_args("settings.updates.available", &[version])),
        _ => None,
    };

    let mut bar = StatusBar::new()
        .h(px(STATUS_BAR_HEIGHT))
        .px(px(12.))
        .flex_shrink_0()
        .left(if ws.active_task.is_some() {
            Spinner::new()
                .xsmall()
                .color(cx.theme().info)
                .into_any_element()
        } else {
            inline_status_dot(status_color).into_any_element()
        })
        .left(div().truncate().text_color(status_color).child(label));

    if let Some(task) = &ws.active_task {
        bar = bar.left(
            ui::icon_button(
                "status-stop-btn",
                IconName::CircleX,
                l10n::tr("help.cancelTask"),
            )
            .small()
            .accessibility_label(l10n::tr("action.cancelTask"))
            .disabled(!task.can_cancel())
            .on_click(ui::ws_click(owner, Workspace::stop_active_task)),
        );
    }
    if let Some(t) = update {
        bar = bar.right(ui::outline_tag(Tag::info(), t));
    }

    if let Some(t) = tab {
        let lines = l10n::tr_plural("count.lines", t.buffer.line_count());
        let serial_monitor = monitor.filter(|_| ws.active_pane() == ConsolePane::Serial);
        let follow = t.auto_follow;
        let follow_label = l10n::tr("statusBar.followOutput");

        let stat_sep = || div().h(px(12.)).child(Separator::vertical());
        let metric_pair = |role: &'static str, value: String, cx: &App| {
            h_flex()
                .items_center()
                .gap(px(4.))
                .child(div().text_color(cx.theme().muted_foreground).child(role))
                .child(
                    div()
                        .font_family(mono_font_family())
                        .text_color(cx.theme().secondary_foreground)
                        .child(value),
                )
        };

        bar = bar.right(
            h_flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .font_family(mono_font_family())
                        .text_color(cx.theme().secondary_foreground)
                        .child(lines),
                )
                .child(stat_sep())
                .map(|row| match serial_monitor {
                    Some(p) => row
                        .child(metric_pair("RX", byte_count(p.session.total_rx_bytes), cx))
                        .child(stat_sep())
                        .child(metric_pair("TX", byte_count(p.session.total_tx_bytes), cx)),
                    None => row.child(
                        div()
                            .font_family(mono_font_family())
                            .text_color(cx.theme().secondary_foreground)
                            .child(byte_count(t.buffer.transcript().len())),
                    ),
                }),
        );

        let follow_btn = Button::new("follow-output")
            .small()
            .selected(follow)
            .toggled(follow)
            .icon(icon(IconName::ArrowDownToLine))
            .label(follow_label.clone())
            .accessibility_label(follow_label)
            .map(|btn| {
                if follow {
                    btn.custom(
                        ButtonCustomVariant::new(cx)
                            .color(cx.theme().primary)
                            .foreground(cx.theme().primary)
                            .hover(cx.theme().primary.opacity(0.28))
                            .active(cx.theme().primary.opacity(0.36)),
                    )
                } else {
                    btn.ghost().text_color(cx.theme().muted_foreground)
                }
            })
            .on_click(ui::ws_click(owner, |w, cx| {
                if let Some(t) = w.active_tab_mut() {
                    t.auto_follow.toggle();
                    cx.notify();
                }
            }));

        bar = bar.right(stat_sep()).right(follow_btn);
    }

    bar.into_any_element()
}

fn byte_count(bytes: usize) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{:.1} KiB", bytes as f64 / 1024.),
        _ => format!("{:.1} MiB", bytes as f64 / 1_048_576.),
    }
}
