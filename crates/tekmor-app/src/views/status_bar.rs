use crate::preferences::SidebarSection;
use crate::theme::{icon, inline_status_dot, mono_font_family};
use crate::ui;
use crate::workspace::Workspace;
use crate::workspace::output::ConsoleKind;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::separator::Separator;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::status_bar::StatusBar;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{ActiveTheme, Selectable as _, Sizable as _};
use gpui_kit::{AnyElement, App, Entity, div, prelude::*, px};
use tekmor_core::l10n;
use tekmor_core::project::FlashMethod;
use tekmor_core::stm32_workflow::WorkflowStage;
use tekmor_core::updater::{UpdateAvailability, UpdateStatus};
use tekmor_workbench::layout::ConsolePane;

pub fn render_status_bar(ws: &Workspace, owner: &Entity<Workspace>, cx: &App) -> AnyElement {
    let tab = if ws.active_section == SidebarSection::ToolLog {
        Some(&ws.tool_log)
    } else {
        ws.visible_project().and_then(|p| {
            ConsoleKind::from_pane(ws.active_pane()).and_then(|kind| p.output.tab(kind))
        })
    };
    let (label, status_color) = ws.active_task.as_ref().map_or_else(
        || {
            ws.visible_project().map_or_else(
                || (l10n::tr("status.ready"), cx.theme().success),
                |p| {
                    let key = if !p.entry.id.is_nil()
                        && ws
                            .tool_status
                            .as_ref()
                            .is_none_or(|s| s.build_issue.is_some())
                    {
                        "statusBar.guidance.installBuildTools"
                    } else if ws.active_pane() == ConsolePane::Serial {
                        if p.serial.is_connected() {
                            "accessibility.connected"
                        } else {
                            "statusBar.guidance.connectSerial"
                        }
                    } else if ws.resolve_project_connection_for(p.entry.id).is_err() {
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
                    } else if !p.entry.id.is_nil() && p.prefs.configuration.cmake.target.is_none() {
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
        .h(px(30.))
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

    if let Some(t) = update {
        bar = bar.right(ui::outline_tag(Tag::info(), t));
    }

    if let Some(t) = tab {
        let lines = l10n::tr_plural("count.lines", t.buffer.line_count());
        let stats = ws
            .visible_project()
            .filter(|_| ws.active_pane() == ConsolePane::Serial)
            .map_or_else(
                || {
                    l10n::tr_args(
                        "status.lines",
                        &[&lines, &byte_count(t.buffer.transcript().len())],
                    )
                },
                |p| {
                    l10n::tr_args(
                        "status.serialLines",
                        &[
                            &lines,
                            &byte_count(p.serial.total_rx_bytes),
                            &byte_count(p.serial.total_tx_bytes),
                        ],
                    )
                },
            );
        let follow = t.auto_follow;
        let follow_label = l10n::tr("statusBar.followOutput");
        bar = bar
            .right(
                div()
                    .font_family(mono_font_family())
                    .text_color(cx.theme().secondary_foreground)
                    .truncate()
                    .child(stats),
            )
            .right(div().h(px(12.)).child(Separator::vertical()))
            .right(
                Button::new("follow-output")
                    .ghost()
                    .xsmall()
                    .selected(follow)
                    .toggled(follow)
                    .icon(icon(IconName::ArrowDownToLine))
                    .label(follow_label.clone())
                    .accessibility_label(follow_label)
                    .on_click(ui::ws_click(owner, |w, cx| {
                        if let Some(t) = w.active_tab_mut() {
                            t.auto_follow = !t.auto_follow;
                            cx.notify();
                        }
                    })),
            );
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
