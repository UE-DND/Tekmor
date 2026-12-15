use crate::components::console_find_bar::{ConsoleFindBar, FindTarget};
use crate::theme::type_scale;
use crate::theme::{FIND_CURRENT, FIND_HIGHLIGHT, hexa, icon, mono_font_family};
use crate::ui;
use crate::workspace::Target;
use crate::workspace::Workspace;
use crate::workspace::output::ConsoleKind;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::scroll::{ScrollableElement as _, ScrollbarAxis};
use gpui_kit::component::{
    ActiveTheme, Disableable as _, Sizable as _, VirtualListScrollHandle, h_flex, v_flex,
    v_virtual_list,
};
use gpui_kit::{
    App, Context, Entity, FocusHandle, FontWeight, HighlightStyle, Hsla, IntoElement, Pixels,
    Render, ScrollStrategy, Size, StyledText, Subscription, Window, combine_highlights, div,
    prelude::*, px,
};
use std::ops::Range;
use std::rc::Rc;
use tekmor_core::l10n;
use tekmor_workbench::ansi::AnsiColor;
use tekmor_workbench::auto_follow::ScrollMetrics;
use tekmor_workbench::console_buffer::LineKind;
use tekmor_workbench::search::MatchField;

pub struct ConsoleViewport {
    kind: ConsoleKind,
    target: Option<Target>,
    ws: Entity<Workspace>,
    scroll_handle: VirtualListScrollHandle,
    find_bar: Entity<ConsoleFindBar>,
    focus_handle: FocusHandle,
    last_line_count: usize,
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
                this.sync_scroll_on_update(cx);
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
            last_line_count: 0,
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

    fn sync_scroll_on_update(&mut self, cx: &mut App) {
        let (count, auto_follow, jump_row, match_nav_seq) = {
            let w = self.ws.read(cx);
            let Some(t) = self.get_tab(w) else { return };
            let (rows, gap) = t.buffer.raw_rows();
            let jump_row = t
                .selected_match
                .as_ref()
                .and_then(|sel| rows.iter().position(|r| r.id == sel.line_id));
            (
                t.buffer.line_count(),
                t.auto_follow,
                jump_row
                    .filter(|_| t.find_open)
                    .map(|x| x + usize::from(gap)),
                t.match_nav_seq,
            )
        };

        let base = self.scroll_handle.base_handle();
        let offset = base.offset();
        let max_off = base.max_offset();
        let bounds = base.bounds();
        let current_metrics = ScrollMetrics::new(
            (-f32::from(offset.y)).max(0.0),
            f32::from(bounds.size.height),
            f32::from(max_off.y) + f32::from(bounds.size.height),
        );
        if let Some(prev) = self.prev_metrics
            && prev.offset_y.to_bits() != current_metrics.offset_y.to_bits()
        {
            let ws_e = self.ws.clone();
            let k = self.kind;
            let pid = self.target;
            cx.defer(move |cx| {
                ws_e.update(cx, |w, cx| {
                    if let Some(tab) = w.console_tab_mut(k, pid) {
                        let old = tab.auto_follow;
                        tab.update_auto_follow(prev, current_metrics);
                        if old != tab.auto_follow {
                            cx.notify();
                        }
                    }
                });
            });
        }
        self.prev_metrics = Some(current_metrics);

        if auto_follow && count > 0 && (count != self.last_line_count || !self.following) {
            self.scroll_handle.scroll_to_bottom();
        } else if let Some(pos) = jump_row
            && self.last_nav_seq != match_nav_seq
        {
            self.scroll_handle
                .scroll_to_item(pos, ScrollStrategy::Center);
        }
        self.last_nav_seq = match_nav_seq;
        self.following = auto_follow;
        self.last_line_count = count;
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
    line: &tekmor_workbench::console_buffer::ConsoleLine,
    prefix_len: usize,
    matches: &[tekmor_workbench::search::ConsoleSearchMatch],
    selected: Option<&tekmor_workbench::search::ConsoleSearchMatch>,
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
        if m.line_id != line.id {
            continue;
        }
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
            let bg = hexa(if is_curr {
                FIND_CURRENT
            } else {
                FIND_HIGHLIGHT
            });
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

impl Render for ConsoleViewport {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let workspace = self.ws.read(cx);
        let build =
            self.kind == ConsoleKind::Build && matches!(self.target, Some(Target::Project(_)));
        let serial = self.kind == ConsoleKind::Serial;
        let ready = workspace
            .tool_status
            .as_ref()
            .is_some_and(|s| s.build_issue.is_none());
        let busy = workspace.busy();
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
        let font_size = workspace.store.data().console_font_size;
        let row_height = (font_size * 1.55).ceil();

        let (find_open, row_count, empty_msg) = match self.get_tab(workspace) {
            Some(tab) => {
                let empty = match self.kind {
                    ConsoleKind::Build => l10n::tr(if build {
                        "console.buildLog.emptyTitle"
                    } else {
                        "console.flash.emptyTitle"
                    }),
                    ConsoleKind::Serial => l10n::tr(if connected {
                        "console.serial.emptyTitleConnected"
                    } else {
                        "console.serial.emptyTitleDisconnected"
                    }),
                    ConsoleKind::ToolLog => l10n::tr("toolLog.emptyTitle"),
                };
                (tab.find_open, tab.buffer.line_count(), empty)
            }
            None => (false, 0, String::new()),
        };

        let sizes = self.row_sizes(row_count, row_height);

        // The virtual list measures just one row for its horizontal scroll range.
        let widest = self
            .get_tab(workspace)
            .and_then(|t| t.buffer.longest_row_index())
            .unwrap_or(0);
        let view_entity = cx.entity();
        let pid_jump = self.target;
        let scroll_owner = cx.weak_entity();
        v_flex()
            .track_focus(&self.focus_handle)
            .on_scroll(move |_, window, _| {
                let weak = scroll_owner.clone();
                window.on_next_frame(move |_, cx| {
                    let _ = weak.update(cx, |view, cx| view.sync_scroll_on_update(cx));
                });
            })
            .size_full()
            .bg(cx.theme().background)
            .when(find_open, |d| d.child(self.find_bar.clone()))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .overflow_hidden()
                    .when(row_count == 0, |d| {
                        d.flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap(px(8.))
                            .text_color(cx.theme().muted_foreground)
                            .child(
                                div().mb(px(10.)).opacity(0.58).child(
                                    icon(if serial {
                                        IconName::Unlink
                                    } else {
                                        IconName::SquareTerminal
                                    })
                                    .size(px(38.)),
                                ),
                            )
                            .child(
                                div()
                                    .text_size(type_scale::HEADING)
                                    .child(empty_msg),
                            )
                            .when(self.kind != ConsoleKind::ToolLog, |d| {
                                d.child(div().text_size(type_scale::BODY).child(l10n::tr(if build {
                                    "console.buildLog.emptySubtitleProject"
                                } else if !serial {
                                    "console.buildLog.emptySubtitleStandalone"
                                } else if connected {
                                    "console.serial.emptySubtitleConnected"
                                } else if can_listen {
                                    "console.serial.emptySubtitleConnect"
                                } else if workspace.serial_devices.is_empty() {
                                    "quickbar.serial.noDevice"
                                } else {
                                    "console.serial.emptySubtitleSelect"
                                })))
                            })
                            .when(serial && !connected, |d| d.child(self.serial_actions(cx)))
                            .when(build, |d| {
                                d.child(
                                    Button::new("start-build")
                                        .small()
                                        .disabled(ready && !matches!(pid_jump,Some(Target::Project(id)) if workspace.can_build(id,false)))
                                        .custom(ButtonCustomVariant::new(cx)
                                            .color(cx.theme().info.opacity(0.08))
                                            .foreground(cx.theme().info)
                                            .hover(cx.theme().info.opacity(0.16))
                                            .active(cx.theme().info.opacity(0.24)))
                                        .mt(px(8.))
                                        .px(px(10.))
                                        .rounded(px(5.))
                                        .text_size(type_scale::BODY)
                                        .on_click(ui::ws_click(&self.ws, move |w, cx| {
                                            if !ready {
                                                w.navigate(
                                                    crate::preferences::Page::Toolchains,
                                                    cx,
                                                );
                                            } else if !busy
                                                && let Some(id) = pid_jump
                                            {
                                                w.run_workflow(
                                                    id,
                                                    tekmor_core::stm32_workflow::WorkflowAction::Build,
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
                    })
                    .when(row_count > 0, |d| {
                        d.child(
                            v_virtual_list(
                                view_entity,
                                "console-rows",
                                sizes,
                                move |this, range, _, cx| {
                                    let w = this.ws.read(cx);
                                    let Some(tab) = this.get_tab(w) else {
                                        return Vec::new();
                                    };
                                    let (rows, gap) = tab.buffer.raw_rows();
                                    let project_root = this
                                        .target
                                        .and_then(|pid|match pid{Target::Project(id)=>w.project(id),_=>None})
                                        .map(|p| p.entry.path.clone());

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
                                            let ts_prefix = if tab.show_timestamps {
                                                line.timestamp
                                                    .as_ref()
                                                    .map_or_default(|ts| format!("{ts}  "))
                                            } else {
                                                String::new()
                                            };
                                            let full = format!("{ts_prefix}{}", line.text);
                                            let (matches, selected) = if tab.find_open {
                                                (
                                                    tab.search_results.matches.as_slice(),
                                                    tab.selected_match.as_ref(),
                                                )
                                            } else {
                                                (&[][..], None)
                                            };
                                            let highlights = build_line_highlights(
                                                line,
                                                ts_prefix.len(),
                                                matches,
                                                selected,
                                                cx,
                                            );
                                            let diag =
                                                tab.diagnostic_for_line(ix, project_root.as_ref());

                                            h_flex()
                                                .id(("con-line", line.id))
                                                .h(px(row_height))
                                                .min_w(px(
                                                    (full
                                                        .chars()
                                                        .map(|c| if c.is_ascii() { 1 } else { 2 })
                                                        .sum::<usize>()
                                                        as f32)
                                                        .mul_add(font_size * 0.62, 44.),
                                                ))
                                                .px(px(10.))
                                                .items_center()
                                                .justify_between()
                                                .font_family(mono_font_family())
                                                .text_size(px(font_size))
                                                .hover(|h| h.bg(cx.theme().sidebar))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .overflow_hidden()
                                                        .whitespace_nowrap()
                                                        .child(
                                                            StyledText::new(full).with_highlights(
                                                                combine_highlights(highlights, []),
                                                            ),
                                                        ),
                                                )
                                                .when_some(diag, |d, path| {
                                                    d.child(
                                                        ui::icon_button("diag-open", IconName::ExternalLink, l10n::tr("action.revealFile"))
                                                            .xsmall()
                                                            .text_color(cx.theme().info)
                                                            .on_click(move |_, _, cx| cx.reveal_path(&path)),
                                                    )
                                                })
                                                .into_any_element()
                                        })
                                        .collect()
                                },
                            )
                            .with_item_to_measure_index(widest)
                            .track_scroll(&self.scroll_handle),
                        )
                        .scrollbar(&self.scroll_handle, ScrollbarAxis::Both)
                    }),
            )
    }
}
