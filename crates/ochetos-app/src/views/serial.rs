use crate::workspace::{Target, Workspace, commands};
use crate::{components::workbench::WorkbenchView, ui};
use gpui_kit::{AnyElement, App, Entity, div, px, relative};
use gpui_kit::{Div, prelude::*};
use ochetos_core::l10n;
use ochetos_workbench::layout::ConsolePane;
/// Standalone monitor with its own session and console.
pub fn render(view: Entity<WorkbenchView>, cx: &App) -> AnyElement {
    let controls = div()
        .id("serial-page-controls")
        .max_w(relative(0.72))
        .h(px(36.))
        .overflow_x_scroll()
        .child(WorkbenchView::console_tools(&view, ConsolePane::Serial, cx));
    ui::page(l10n::tr("pane.serial"), controls, view, cx)
}

/// Bind the monitor toggle to the session shown by this page.
pub(super) fn bind_actions(root: Div, target: Target, ws: &Entity<Workspace>) -> Div {
    let owner = ws.clone();
    root.on_action(move |_: &commands::ToggleSerialMonitor, _, cx| {
        owner.update(cx, |w, cx| {
            if matches!(target, Target::Project(_)) {
                w.show_pane(ochetos_workbench::layout::ConsolePane::Serial, cx);
            }
            w.toggle_serial_monitor(target, cx);
        });
    })
}
