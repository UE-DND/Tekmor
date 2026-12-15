use crate::components::console_viewport::ConsoleViewport;
use crate::theme::icon;
use crate::theme::type_scale;
use crate::ui;
use crate::workspace::Workspace;
use crate::workspace::output::ConsoleKind;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::separator::Separator;
use gpui_kit::component::{
    ActiveTheme, Selectable as _, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::{
    App, ClipboardItem, Context, Entity, IntoElement, Render, Window, div, prelude::*, px,
};
use tekmor_core::l10n;

pub struct ToolLogView {
    ws: Entity<Workspace>,
    console: Entity<ConsoleViewport>,
}

impl ToolLogView {
    /// Keep log commands scoped to this page, even with an open project.
    pub(super) fn bind_actions(
        root: gpui_kit::Div,
        view: &Entity<Self>,
        ws: &Entity<Workspace>,
    ) -> gpui_kit::Div {
        use crate::workspace::commands;
        let find = view.clone();
        let next = ws.clone();
        let prev = ws.clone();
        let clear = ws.clone();
        let step = |ws: &Entity<Workspace>, forward: bool, cx: &mut App| {
            ws.update(cx, |w, cx| {
                if w.tool_log.find_open || !w.tool_log.search_query.is_empty() {
                    if !w.tool_log.find_open {
                        w.tool_log.open_find(false);
                    }
                    w.tool_log.step_match(forward);
                    cx.notify();
                }
            });
        };
        root.on_action(move |_: &commands::FindInConsole, window, cx| {
            find.update(cx, |log, cx| log.find(false, window, cx));
        })
        .on_action(move |_: &commands::FindNextMatch, _, cx| {
            step(&next, true, cx);
        })
        .on_action(move |_: &commands::FindPrevMatch, _, cx| {
            step(&prev, false, cx);
        })
        .on_action(move |_: &commands::ClearActiveConsole, _, cx| {
            clear.update(cx, |w, cx| {
                w.tool_log.clear();
                cx.notify();
            });
        })
    }
    fn find(&self, toggle: bool, window: &mut Window, cx: &mut App) {
        let open = self.ws.update(cx, |w, cx| {
            let open = w.tool_log.open_find(toggle);
            cx.notify();
            open
        });
        if open {
            self.console
                .update(cx, |view, cx| view.focus_find(window, cx));
        }
    }

    pub fn new(ws: Entity<Workspace>, window: &mut Window, cx: &mut Context<'_, Self>) -> Self {
        let console =
            cx.new(|cx| ConsoleViewport::new(ConsoleKind::ToolLog, None, ws.clone(), window, cx));
        Self { ws, console }
    }
}

impl Render for ToolLogView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let ws_copy = self.ws.clone();
        let find_open = self.ws.read(cx).tool_log.find_open;
        let this = cx.entity();

        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .child(
                h_flex()
                    .w_full()
                    .h(px(36.))
                    .flex_shrink_0()
                    .px(px(14.))
                    .items_center()
                    .justify_between()
                    .bg(cx.theme().sidebar)
                    .child(
                        div()
                            .text_size(type_scale::HEADING)
                            .font_semibold()
                            .child(l10n::tr("toolLog.title")),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                ui::icon_button(
                                    "tool-log-find",
                                    IconName::Search,
                                    l10n::tr("action.searchActiveConsole"),
                                )
                                .small()
                                .selected(find_open)
                                .toggled(find_open)
                                .on_click(move |_, window, cx| {
                                    this.update(cx, |v, cx| v.find(true, window, cx));
                                }),
                            )
                            .child(
                                Button::new("tool-log-copy-all")
                                    .outline()
                                    .small()
                                    .icon(icon(IconName::Copy))
                                    .label(l10n::tr("console.copyAll"))
                                    .on_click(move |_, _, cx| {
                                        let text = ws_copy
                                            .read(cx)
                                            .tool_log
                                            .buffer
                                            .transcript()
                                            .to_string();
                                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                                    }),
                            )
                            .child(
                                Button::new("tool-log-clear")
                                    .outline()
                                    .small()
                                    .icon(icon(IconName::Trash))
                                    .label(l10n::tr("action.clearActiveConsole"))
                                    .on_click(ui::ws_click(&self.ws, |w, cx| {
                                        w.tool_log.clear();
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(Separator::horizontal())
            .child(div().flex_1().overflow_hidden().child(self.console.clone()))
    }
}
