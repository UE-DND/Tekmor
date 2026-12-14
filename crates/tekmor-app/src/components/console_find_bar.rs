use crate::theme::icon;
use crate::ui;
use crate::workspace::Workspace;
use crate::workspace::output::{ConsoleKind, ConsoleTabState};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme, Disableable as _, Sizable as _, h_flex};
use gpui_kit::{
    App, Context, Entity, FocusHandle, Focusable, Subscription, Window, div, prelude::*, px,
};
use tekmor_core::l10n;
use uuid::Uuid;

pub struct ConsoleFindBar {
    input: Entity<InputState>,
    kind: ConsoleKind,
    project_id: Option<Uuid>,
    ws: Entity<Workspace>,
    _sub: Subscription,
}

fn update_tab(
    ws: &Entity<Workspace>,
    kind: ConsoleKind,
    project_id: Option<Uuid>,
    cx: &mut App,
    f: impl FnOnce(&mut ConsoleTabState),
) {
    ws.update(cx, |w, cx| {
        if let Some(tab) = w.console_tab_mut(kind, project_id) {
            f(tab);
        }
        cx.notify();
    });
}

impl ConsoleFindBar {
    pub fn new(
        kind: ConsoleKind,
        project_id: Option<Uuid>,
        ws: Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(l10n::tr("action.searchActiveConsole"))
        });
        let ws_sub = ws.clone();
        let sub = cx.subscribe(&input, move |this, input_entity, event, cx| match event {
            InputEvent::Change => {
                let query = input_entity.read(cx).value().to_string();
                update_tab(&ws_sub, this.kind, this.project_id, cx, |t| {
                    t.set_query(query);
                });
            }
            InputEvent::PressEnter { shift, .. } => {
                update_tab(&ws_sub, this.kind, this.project_id, cx, |t| {
                    t.step_match(!*shift);
                });
            }
            _ => {}
        });
        Self {
            input,
            kind,
            project_id,
            ws,
            _sub: sub,
        }
    }

    pub fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.read(cx).focus_handle(cx)
    }
}

impl Render for ConsoleFindBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let (total, active_idx) = self
            .ws
            .read(cx)
            .console_tab(self.kind, self.project_id)
            .map_or_default(|t| {
                (
                    t.search_results.matches.len(),
                    t.search_results.index_of(t.selected_match.as_ref()),
                )
            });

        let kind = self.kind;
        let pid = self.project_id;
        let escape = self.ws.clone();

        h_flex()
            .on_key_down(move |event, _, cx| {
                if event.keystroke.key == "escape" {
                    update_tab(&escape, kind, pid, cx, |t| t.find_open = false);
                }
            })
            .w_full()
            .h(px(34.))
            .flex_shrink_0()
            .px(px(8.))
            .items_center()
            .gap(px(6.))
            .bg(cx.theme().sidebar)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                div().w(px(240.)).child(
                    Input::new(&self.input).xsmall().prefix(
                        icon(IconName::Search)
                            .size(px(13.))
                            .text_color(cx.theme().muted_foreground),
                    ),
                ),
            )
            .child(ui::caption(
                if total == 0 {
                    "0 / 0".into()
                } else {
                    format!("{active_idx} / {total}")
                },
                cx,
            ))
            .children(
                [
                    (
                        "find-prev-btn",
                        IconName::ArrowUp,
                        "action.findPrevious",
                        false,
                    ),
                    (
                        "find-next-btn",
                        IconName::ArrowDown,
                        "action.findNext",
                        true,
                    ),
                ]
                .map(|(id, icon_name, tip_key, forward)| {
                    ui::icon_button(id, icon_name, l10n::tr(tip_key))
                        .xsmall()
                        .disabled(total == 0)
                        .on_click(ui::ws_click(&self.ws, move |w, cx| {
                            if let Some(tab) = w.console_tab_mut(kind, pid) {
                                tab.step_match(forward);
                            }
                            cx.notify();
                        }))
                }),
            )
            .child(div().flex_1())
            .child(
                ui::icon_button(
                    "find-close-btn",
                    IconName::Close,
                    l10n::tr("accessibility.closeSearch"),
                )
                .xsmall()
                .on_click(ui::ws_click(&self.ws, move |w, cx| {
                    if let Some(tab) = w.console_tab_mut(kind, pid) {
                        tab.find_open = false;
                    }
                    cx.notify();
                })),
            )
    }
}
