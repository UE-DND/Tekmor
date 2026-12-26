use crate::components::console_find_bar::{ConsoleFindBar, FindTarget};
use crate::theme::type_scale;
use crate::theme::{find_background, icon, mono_font_family};
use crate::ui;
use crate::workspace::Target;
use crate::workspace::Workspace;
use crate::workspace::output::ConsoleKind;
use gpui_kit::assets::IconName;
use gpui_kit::base::ScrollBounce;
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::scroll::{ScrollableElement as _, Scrollbar};
use gpui_kit::component::{
    ActiveTheme, Disableable as _, Sizable as _, VirtualListScrollHandle, h_flex, v_flex,
    v_virtual_list,
};
use gpui_kit::{
    App, Context, Entity, FocusHandle, FontWeight, HighlightStyle, Hsla, IntoElement, Pixels,
    Render, ScrollStrategy, Size, StyledText, Subscription, Window, combine_highlights, div,
    prelude::*, px,
};
use ochetos_core::l10n;
use ochetos_workbench::BuildDiagnosticLocation;
use ochetos_workbench::ansi::AnsiColor;
use ochetos_workbench::auto_follow::ScrollMetrics;
use ochetos_workbench::console_buffer::{LineKind, display_columns};
use ochetos_workbench::search::MatchField;
use std::ops::Range;
use std::rc::Rc;

pub struct ConsoleViewport {
    kind: ConsoleKind,
    target: Option<Target>,
    ws: Entity<Workspace>,
    scroll_handle: VirtualListScrollHandle,
    find_bar: Entity<ConsoleFindBar>,
    focus_handle: FocusHandle,
    last_row: Option<usize>,
    last_nav_seq: u64,
    following: bool,
    prev_metrics: Option<ScrollMetrics>,
    cached_sizes: Rc<Vec<Size<Pixels>>>,
    cached_sizes_key: (usize, u32),
    _sub: Subscription,
}

impl ConsoleViewport {
    fn serial_actions(&self, cx: &App) -> gpui_kit::Div {
        let primary = cx.theme().primary;
        let style = ButtonCustomVariant::new(cx)
            .hover(primary.opacity(0.16))
            .active(primary.opacity(0.24));
        let button = |id: &'static str, key: &str| {
            Button::new(id)
                .xsmall()
                .rounded(px(5.))
                .px(px(10.))
                .text_size(type_scale::CAPTION)
                .label(l10n::tr(key))
        };
        h_flex()
            .gap(px(6.))
            .mt(px(10.))
            .child(
                button("refresh-devices", "action.refreshDevices")
                    .custom(style.foreground(primary).color(primary.opacity(0.08)))
                    .on_click(ui::ws_click(&self.ws, |w, _| w.refresh_hardware())),
            )
            .child(
                button("view-devices", "action.viewDevices")
                    .custom(style.foreground(cx.theme().secondary_foreground))
                    .on_click(ui::ws_click(&self.ws, |w, cx| {
                        w.navigate(crate::preferences::Page::Devices, cx);
                    })),
            )
    }

    pub fn new(
        kind: ConsoleKind,
        target: Option<Target>,
        ws: Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        let find_bar = cx.new(|cx| {
            ConsoleFindBar::new(
                FindTarget::Console { kind, target },
                ws.clone(),
                focus_handle.clone(),
                window,
                cx,
            )
        });
        let sub = cx.observe(&ws, |this, ws, cx| {
            if this.is_visible(ws.read(cx)) {
                cx.notify();
            }
        });
        Self {
            kind,
            target,
            ws,
            scroll_handle: VirtualListScrollHandle::new(),
            find_bar,
            focus_handle,
            last_row: None,
            last_nav_seq: 0,
            following: false,
            prev_metrics: None,
            cached_sizes: Rc::new(Vec::new()),
            cached_sizes_key: (0, 0),
            _sub: sub,
        }
    }

    fn row_sizes(&mut self, row_count: usize, row_height: f32) -> Rc<Vec<Size<Pixels>>> {
        let key = (row_count, row_height.to_bits());
        if self.cached_sizes_key != key {
            self.cached_sizes = Rc::new(vec![
                Size {
                    width: px(1.),
                    height: px(row_height),
                };
                row_count
            ]);
            self.cached_sizes_key = key;
        }
        self.cached_sizes.clone()
    }

    pub fn focus_find(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.find_bar
            .update(cx, |bar, cx| bar.focus_and_select(window, cx));
    }

    fn sync_scroll(&mut self, window: &Window, cx: &App, font_size: f32, row_height: f32) {
        let Some(tab) = self.get_tab(self.ws.read(cx)) else {
            return;
        };
        let (rows, gap) = tab.buffer.raw_rows();
        let last = rows.back().map(|line| line.id);
        let base = self.scroll_handle.base_handle();
        if rows.is_empty() {
            base.set_offset(gpui_kit::Point::default());
            self.prev_metrics = None;
        } else if tab.find_open
            && self.last_nav_seq != tab.match_nav_seq
            && let Some(sel) = &tab.selected_match
            && let Some(idx) = sel.line_id.checked_sub(rows[0].id)
            && let Some(line) = rows.get(idx)
        {
            self.scroll_handle
                .scroll_to_item(idx + usize::from(gap), ScrollStrategy::Top);
            let full = row_text(line, tab.show_timestamps);
            let prefix = match sel.field {
                MatchField::Timestamp => 0,
                MatchField::Text => full.len() - line.text.len(),
            };
            let mut run = window.text_style().to_run(full.len());
            run.font.family = mono_font_family().into();
            let shaped = window
                .text_system()
                .shape_line(full.into(), px(font_size), &[run], None);
            let start = shaped.x_for_index(prefix + sel.range.start);
            let end = shaped.x_for_index(prefix + sel.range.end);
            let available = (base.bounds().size.width - px(20.) - Scrollbar::width()).max(px(0.));
            let mut offset = base.offset();
            let left = start.min(end);
            let right = start.max(end);
            offset.x = offset.x.clamp(-left, (available - right).max(-left));
            base.set_offset(offset);
        } else if tab.auto_follow
            && (last != self.last_row
                || !self.following
                || self.cached_sizes_key.1 != row_height.to_bits())
        {
            self.scroll_handle.scroll_to_bottom();
        }
        self.last_nav_seq = tab.match_nav_seq;
        self.following = tab.auto_follow;
        self.last_row = last;
    }

    fn observe_scroll(&mut self, cx: &mut Context<'_, Self>) {
        let base = self.scroll_handle.base_handle();
        let height = f32::from(base.bounds().size.height);
        let current = ScrollMetrics::new(
            (-f32::from(base.offset().y)).max(0.),
            height,
            f32::from(base.max_offset().y) + height,
        );
        let Some(prev) = self.prev_metrics.replace(current) else {
            return;
        };
        if self.following && height < prev.visible_height && current.distance_from_bottom() > 0. {
            self.scroll_handle.scroll_to_bottom();
            let id = cx.entity_id();
            cx.defer(move |cx| cx.notify(id));
        } else if prev.offset_y.to_bits() != current.offset_y.to_bits() {
            let kind = self.kind;
            let target = self.target;
            let ws = self.ws.clone();
            cx.defer(move |cx| {
                ws.update(cx, |w, cx| {
                    if let Some(tab) = w.console_tab_mut(kind, target) {
                        let old = tab.auto_follow;
                        tab.update_auto_follow(prev, current);
                        if old != tab.auto_follow {
                            cx.notify();
                        }
                    }
                });
            });
        }
    }

    fn is_visible(&self, ws: &Workspace) -> bool {
        match self.kind {
            ConsoleKind::ToolLog => ws.active_page == crate::preferences::Page::Toolchains,
            ConsoleKind::Build | ConsoleKind::Serial => ws.active_target() == self.target,
        }
    }

    fn get_tab<'a>(
        &self,
        ws: &'a Workspace,
    ) -> Option<&'a crate::workspace::output::ConsoleTabState> {
        ws.console_tab(self.kind, self.target)
    }
}

fn row_text(line: &ochetos_workbench::console_buffer::ConsoleLine, timestamps: bool) -> String {
    if timestamps && let Some(ts) = &line.timestamp {
        format!("{ts}  {}", line.text)
    } else {
        line.text.clone()
    }
}

fn ansi_to_hsla(c: AnsiColor, dim: bool, cx: &App) -> Hsla {
    let t = cx.theme();
    let mut hsla = match c {
        AnsiColor::Black | AnsiColor::BrightBlack => t.muted_foreground,
        AnsiColor::Red | AnsiColor::BrightRed => t.danger,
        AnsiColor::Green | AnsiColor::BrightGreen => t.success,
        AnsiColor::Yellow | AnsiColor::BrightYellow => t.warning,
        AnsiColor::Blue | AnsiColor::BrightBlue => t.info,
        AnsiColor::Magenta | AnsiColor::BrightMagenta => t.magenta,
        AnsiColor::Cyan | AnsiColor::BrightCyan => t.cyan,
        AnsiColor::White | AnsiColor::BrightWhite => t.foreground,
    };
    if dim {
        hsla.a *= 0.65;
    }
    hsla
}

fn build_line_highlights(
    line: &ochetos_workbench::console_buffer::ConsoleLine,
    prefix_len: usize,
    matches: &[ochetos_workbench::search::ConsoleSearchMatch],
    selected: Option<&ochetos_workbench::search::ConsoleSearchMatch>,
    cx: &App,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let t = cx.theme();
    let mut highlights = Vec::new();
    let base_color: Hsla = match line.kind {
        LineKind::Error => t.danger,
        LineKind::Warning => t.warning,
        LineKind::Success => t.success,
        LineKind::Command | LineKind::Tx => t.info,
        LineKind::Info => t.secondary_foreground,
        LineKind::Normal => t.foreground,
    };
    if !line.text.is_empty() && line.kind != LineKind::Normal {
        highlights.push((
            prefix_len..prefix_len + line.text.len(),
            HighlightStyle {
                color: Some(base_color),
                ..Default::default()
            },
        ));
    }

    let mut cursor = prefix_len;
    for run in &line.style_runs {
        let end = (cursor + run.utf8_length).min(prefix_len + line.text.len());
        if end > cursor && !run.style.is_plain() {
            highlights.push((
                cursor..end,
                HighlightStyle {
                    color: run
                        .style
                        .foreground
                        .map(|fg| ansi_to_hsla(fg, run.style.dim, cx)),
                    font_weight: run.style.bold.then_some(FontWeight::BOLD),
                    ..Default::default()
                },
            ));
        }
        cursor = end;
    }

    for m in matches {
        let (start, end) = match m.field {
            MatchField::Timestamp => (
                m.range.start,
                m.range
                    .end
                    .min(line.timestamp.as_ref().map_or(0, String::len))
                    .min(prefix_len),
            ),
            MatchField::Text => (
                prefix_len + m.range.start,
                (prefix_len + m.range.end).min(prefix_len + line.text.len()),
            ),
        };
        if end > start {
            let is_curr = selected == Some(m);
            let bg = find_background(is_curr, cx);
            highlights.push((
                start..end,
                HighlightStyle {
                    background_color: Some(bg),
                    ..Default::default()
                },
            ));
        }
    }

    highlights
}

impl ConsoleViewport {
    fn render_empty(&self, cx: &App) -> gpui_kit::Div {
        let workspace = self.ws.read(cx);
        let project = match (self.kind, self.target) {
            (ConsoleKind::Build, Some(Target::Project(id))) => Some(id),
            _ => None,
        };
        let serial = self.kind == ConsoleKind::Serial;
        let ready = workspace
            .tool_status
            .as_ref()
            .is_some_and(|s| s.build_issue.is_none());
        let selected = self.target.and_then(|id| workspace.target(id));
        let can_listen = selected.is_some_and(|p| {
            workspace
                .serial_devices
                .iter()
                .any(|d| Some(&d.id) == p.prefs.selected_monitor_port.as_ref())
        });
        let connected = self
            .target
            .and_then(|id| workspace.monitor(id))
            .is_some_and(|m| m.session.is_connected());
        let empty_msg = l10n::tr(match self.kind {
            ConsoleKind::Build if project.is_some() => "console.buildLog.emptyTitle",
            ConsoleKind::Build => "console.flash.emptyTitle",
            ConsoleKind::ToolLog => "toolLog.emptyTitle",
            ConsoleKind::Serial if connected => "console.serial.emptyTitleConnected",
            ConsoleKind::Serial if can_listen => "console.serial.emptyTitleDisconnected",
            ConsoleKind::Serial if workspace.serial_devices.is_empty() => {
                "quickbar.serial.noDevice"
            }
            ConsoleKind::Serial => "quickbar.serial.selectMonitor",
        });
        let glyph = if serial && !connected {
            IconName::Unlink
        } else {
            IconName::SquareTerminal
        };
        v_flex()
            .relative()
            .flex_1()
            .overflow_hidden()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .text_color(cx.theme().muted_foreground)
            .child(
                div()
                    .mb(px(10.))
                    .opacity(0.58)
                    .child(icon(glyph).size(px(38.))),
            )
            .child(div().text_size(type_scale::HEADING).child(empty_msg))
            .when(project.is_some() && ready, |d| {
                d.child(
                    div()
                        .text_size(type_scale::BODY)
                        .child(l10n::tr("console.buildLog.emptySubtitleProject")),
                )
            })
            .when(serial && !connected, |d| d.child(self.serial_actions(cx)))
            .when_some(project, |d, id| {
                let style = ButtonCustomVariant::new(cx)
                    .color(cx.theme().info.opacity(0.08))
                    .foreground(cx.theme().info)
                    .hover(cx.theme().info.opacity(0.16))
                    .active(cx.theme().info.opacity(0.24));
                d.child(
                    Button::new("start-build")
                        .small()
                        .disabled(ready && !workspace.can_build(id, false))
                        .custom(style)
                        .mt(px(8.))
                        .px(px(10.))
                        .rounded(px(5.))
                        .text_size(type_scale::BODY)
                        .on_click(ui::ws_click(&self.ws, move |w, cx| {
                            if !ready {
                                w.navigate(crate::preferences::Page::Toolchains, cx);
                            } else if w.can_build(id, false) {
                                w.run_workflow(
                                    Target::Project(id),
                                    ochetos_core::stm32_workflow::WorkflowAction::Build,
                                    None,
                                    None,
                                    cx,
                                );
                            }
                        }))
                        .label(l10n::tr(if ready {
                            "action.startBuild"
                        } else {
                            "action.openTools"
                        })),
                )
            })
    }

    fn render_rows(
        &self,
        range: Range<usize>,
        font_size: f32,
        row_height: f32,
        cx: &App,
    ) -> Vec<gpui_kit::AnyElement> {
        let w = self.ws.read(cx);
        let Some(tab) = self.get_tab(w) else {
            return Vec::new();
        };
        let (rows, gap) = tab.buffer.raw_rows();
        let project_root = match self.target {
            Some(Target::Project(id)) => w.project(id).map(|p| p.entry.path.as_path()),
            _ => None,
        };

        range
            .map(|ix| {
                let Some(line) = ix
                    .checked_sub(usize::from(gap))
                    .and_then(|idx| rows.get(idx))
                else {
                    return div()
                        .px(px(10.))
                        .h(px(row_height))
                        .child("…")
                        .into_any_element();
                };
                let full = row_text(line, tab.show_timestamps);
                let (matches, selected) = if tab.find_open {
                    (
                        tab.search_results.for_line(line.id),
                        tab.selected_match.as_ref(),
                    )
                } else {
                    (&[][..], None)
                };
                let highlights = build_line_highlights(
                    line,
                    full.len() - line.text.len(),
                    matches,
                    selected,
                    cx,
                );
                let diag = if self.kind == ConsoleKind::Serial {
                    None
                } else {
                    BuildDiagnosticLocation::parse(&line.text)
                        .and_then(|loc| loc.resolve_path(project_root))
                };

                h_flex()
                    .id(("con-line", line.id))
                    .h(px(row_height))
                    .line_height(px(row_height))
                    .w_full()
                    .min_w(
                        px((display_columns(&full) as f32).mul_add(font_size * 0.62, 44.))
                            + Scrollbar::width(),
                    )
                    .pl(px(10.))
                    .pr(px(10.) + Scrollbar::width())
                    .items_center()
                    .justify_between()
                    .font_family(mono_font_family())
                    .text_size(px(font_size))
                    .hover(|h| h.bg(cx.theme().sidebar))
                    .child(div().flex_1().overflow_hidden().whitespace_nowrap().child(
                        StyledText::new(full).with_highlights(combine_highlights(highlights, [])),
                    ))
                    .when_some(diag, |d, path| {
                        d.child(
                            ui::icon_button(
                                "diag-open",
                                IconName::ExternalLink,
                                l10n::tr("action.revealFile"),
                            )
                            .small()
                            .text_color(cx.theme().info)
                            .on_click(ui::ws_click(
                                &self.ws,
                                move |w, _| {
                                    w.reveal_diagnostic(path.clone());
                                },
                            )),
                        )
                    })
                    .into_any_element()
            })
            .collect()
    }
}

impl Render for ConsoleViewport {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let workspace = self.ws.read(cx);
        let font_size = workspace.store.data().console_font_size;
        let row_height = (font_size * 1.55).ceil();
        self.sync_scroll(window, cx, font_size, row_height);
        let tab = self.get_tab(workspace);
        let container = v_flex()
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(cx.theme().background)
            .when(tab.is_some_and(|t| t.find_open), |d| {
                d.child(self.find_bar.clone())
            });
        let Some(tab) = tab.filter(|t| t.buffer.line_count() != 0) else {
            return container.child(self.render_empty(cx));
        };

        // The virtual list measures just one row for its horizontal scroll range.
        let widest = tab.buffer.longest_row_index().unwrap_or(0);
        let sizes = self.row_sizes(tab.buffer.line_count(), row_height);
        let rows = v_virtual_list(
            cx.entity(),
            "console-rows",
            sizes,
            move |view, range, _, cx| view.render_rows(range, font_size, row_height, cx),
        )
        .with_item_to_measure_index(widest)
        .track_scroll(&self.scroll_handle);

        // Each track overlays its own parent. Leave the bottom strip outside the
        // clipped list so even a partially visible row stays clear of the thumb.
        let owner = cx.weak_entity();
        container.child(
            div()
                .relative()
                .flex_1()
                .overflow_hidden()
                .pb(Scrollbar::width())
                .child(
                    div()
                        .relative()
                        .size_full()
                        .on_children_prepainted(move |_, _, cx| {
                            let _ = owner.update(cx, Self::observe_scroll);
                        })
                        .overflow_hidden()
                        .child(ScrollBounce::new(
                            "console-scroll",
                            &self.scroll_handle,
                            rows,
                        ))
                        .vertical_scrollbar(&self.scroll_handle),
                )
                .horizontal_scrollbar(&self.scroll_handle),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{ConsoleKind, ConsoleViewport, Target, Workspace};
    use crate::preferences::{Page, PreferencesStore};
    use gpui_kit::component::scroll::Scrollbar;
    use gpui_kit::{
        AppContext as _, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, point, px,
        size,
    };
    use uuid::Uuid;

    #[gpui_kit::test]
    fn long_log_keeps_last_row_above_track_and_reveals_distant_matches(cx: &mut TestAppContext) {
        let _guard = crate::lock_workspace_test();
        cx.update(gpui_kit::init);
        let root = std::env::temp_dir().join(format!("ochetos-console-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let _cleanup =
            std::mem::DropGuard::new(root.clone(), |dir| std::fs::remove_dir_all(dir).unwrap());
        let mut store = PreferencesStore::load_or_default(root.join("settings.json")).unwrap();
        store.data_mut().auto_check_updates = false;
        store.data_mut().last_page = Some(Page::Flash);
        let ws = cx.new(|cx| Workspace::initialize(store, cx));
        let owner = ws.clone();
        let viewport = size(px(360.), px(180.));
        let window = cx.open_window(viewport, move |window, cx| {
            ConsoleViewport::new(ConsoleKind::Build, Some(Target::Flash), owner, window, cx)
        });
        let scroll = window
            .update(cx, |view, _, _| view.scroll_handle.clone())
            .unwrap();
        let handle = scroll.base_handle();
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        ws.update(&mut cx, |w, cx| {
            w.active_tab_mut().unwrap().append_stream(&format!(
                "{}{}match\n",
                "info\n".repeat(50),
                "x".repeat(150)
            ));
            cx.notify();
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(handle.max_offset().x > viewport.width);
        assert!(handle.max_offset().y > viewport.height);
        assert_eq!(-handle.offset().y, handle.max_offset().y);
        assert!(handle.bounds().bottom() <= viewport.height - Scrollbar::width());

        cx.simulate_resize(size(px(320.), px(150.)));
        cx.simulate_scale_factor_change(1.5);
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(-handle.offset().y, handle.max_offset().y);
        let scroll_by = |dy| ScrollEvent {
            position: point(px(90.), px(70.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            ..ScrollEvent::default()
        };
        cx.simulate_event(ScrollEvent {
            delta: ScrollDelta::Pixels(point(px(-80.), px(0.))),
            ..scroll_by(0.)
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(handle.offset().x < px(0.));
        assert_eq!(-handle.offset().y, handle.max_offset().y);
        cx.simulate_event(scroll_by(120.));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let paused = handle.offset().y;
        assert!(paused > -handle.max_offset().y);
        ws.update(&mut cx, |w, cx| {
            let tab = w.active_tab_mut().unwrap();
            assert!(!tab.auto_follow);
            tab.append_stream("more output\n");
            cx.notify();
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(handle.offset().y, paused);
        cx.simulate_event(scroll_by(-200.));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        ws.update(&mut cx, |w, cx| {
            let tab = w.active_tab_mut().unwrap();
            assert!(tab.auto_follow);
            tab.open_find(false);
            tab.set_query("match".into());
            cx.notify();
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(-handle.offset().x > viewport.width);
        assert!(handle.max_offset().y + handle.offset().y <= px(30.));
        ws.update(&mut cx, |w, cx| {
            w.active_tab_mut().unwrap().clear();
            cx.notify();
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(handle.offset(), point(px(0.), px(0.)));
    }
}
