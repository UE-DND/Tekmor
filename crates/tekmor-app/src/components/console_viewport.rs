use crate::components::console_find_bar::ConsoleFindBar;
use crate::theme::type_scale;
use crate::theme::{FIND_CURRENT, FIND_HIGHLIGHT, hexa, icon, mono_font_family};
use crate::ui;
use crate::workspace::Workspace;
use crate::workspace::output::ConsoleKind;
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme, VirtualListScrollHandle, h_flex, v_flex, v_virtual_list};
use gpui_kit::{
    App, Context, Entity, FocusHandle, FontWeight, HighlightStyle, Hsla, IntoElement, Render,
    ScrollStrategy, Size, StyledText, Subscription, Window, combine_highlights, div, prelude::*,
    px,
};
use std::ops::Range;
use std::rc::Rc;
use tekmor_core::l10n;
use tekmor_workbench::ansi::AnsiColor;
use tekmor_workbench::auto_follow::ScrollMetrics;
use tekmor_workbench::console_buffer::LineKind;
use tekmor_workbench::search::MatchField;
use uuid::Uuid;

pub struct ConsoleViewport {
    kind: ConsoleKind,
    project_id: Option<Uuid>,
    ws: Entity<Workspace>,
    scroll_handle: VirtualListScrollHandle,
    find_bar: Entity<ConsoleFindBar>,
    last_line_count: usize,
    last_jump: Option<usize>,
    following: bool,
    prev_metrics: Option<ScrollMetrics>,
    _sub: Subscription,
}

impl ConsoleViewport {
    fn serial_actions(&self, cx: &App) -> gpui_kit::Div {
        let mut actions = h_flex().gap(px(6.)).mt(px(10.));
        for (id, key) in [
            ("refresh-devices", "action.refreshDevices"),
            ("view-devices", "action.viewDevices"),
        ] {
            let refresh = id == "refresh-devices";
            actions = actions.child(
                div()
                    .id(id)
                    .cursor_pointer()
                    .rounded(px(5.))
                    .px(px(10.))
                    .py(px(3.))
                    .text_size(type_scale::CAPTION)
                    .text_color(cx.theme().secondary_foreground)
                    .when(refresh, |d| {
                        d.text_color(cx.theme().primary)
                            .bg(cx.theme().primary.opacity(0.08))
                    })
                    .hover(|h| h.bg(cx.theme().primary.opacity(0.16)))
                    .child(l10n::tr(key))
                    .on_click(ui::ws_click(&self.ws, move |w, cx| {
                        if refresh {
                            w.refresh_hardware();
                        } else {
                            w.select_section(crate::preferences::SidebarSection::Devices, cx);
                        }
                    })),
            );
        }
        actions
    }

    pub fn new(
        kind: ConsoleKind,
        project_id: Option<Uuid>,
        ws: Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let find_bar = cx.new(|cx| ConsoleFindBar::new(kind, project_id, ws.clone(), window, cx));
        let sub = cx.observe(&ws, |this, _, cx| {
            this.sync_scroll_on_update(cx);
            cx.notify();
        });
        Self {
            kind,
            project_id,
            ws,
            scroll_handle: VirtualListScrollHandle::new(),
            find_bar,
            last_line_count: 0,
            last_jump: None,
            following: false,
            prev_metrics: None,
            _sub: sub,
        }
    }

    pub fn find_focus_handle(&self, cx: &App) -> FocusHandle {
        self.find_bar.read(cx).focus_handle(cx)
    }

    fn sync_scroll_on_update(&mut self, cx: &mut App) {
        let (count, auto_follow, jump_row) = {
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
            let pid = self.project_id;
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
            && self.last_jump != jump_row
        {
            self.scroll_handle
                .scroll_to_item(pos, ScrollStrategy::Center);
        }
        self.last_jump = jump_row;
        self.following = auto_follow;
        self.last_line_count = count;
    }

    fn get_tab<'a>(
        &self,
        ws: &'a Workspace,
    ) -> Option<&'a crate::workspace::output::ConsoleTabState> {
        ws.console_tab(self.kind, self.project_id)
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
        if m.line_id == line.id && m.field == MatchField::Text {
            let start = prefix_len + m.range.start;
            let end = (prefix_len + m.range.end).min(prefix_len + line.text.len());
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
    }

    highlights
}

impl Render for ConsoleViewport {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let workspace = self.ws.read(cx);
        let build =
            self.kind == ConsoleKind::Build && self.project_id.is_some_and(|id| !id.is_nil());
        let serial = self.kind == ConsoleKind::Serial;
        let ready = workspace
            .tool_status
            .as_ref()
            .is_some_and(|s| s.build_issue.is_none());
        let busy = workspace.busy();
        let selected = workspace.visible_project();
        let can_listen = selected.is_some_and(|p| {
            workspace
                .serial_devices
                .iter()
                .any(|d| Some(&d.id) == p.prefs.selected_monitor_port.as_ref())
        });
        let connected = selected.is_some_and(|p| p.serial.is_connected());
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

        let sizes = Rc::new(vec![
            Size {
                width: px(1.),
                height: px(row_height),
            };
            row_count
        ]);

        // The virtual list measures just one row for its horizontal scroll range.
        let widest = self
            .get_tab(workspace)
            .and_then(|t| t.buffer.longest_row_index())
            .unwrap_or(0);
        let view_entity = cx.entity();
        let pid_jump = self.project_id;
        let scroll_owner = cx.weak_entity();
        v_flex()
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
                                    div()
                                        .id("start-build")
                                        .mt(px(8.))
                                        .px(px(10.))
                                        .py(px(4.))
                                        .rounded(px(5.))
                                        .cursor_pointer()
                                        .bg(cx.theme().info.opacity(0.08))
                                        .text_color(cx.theme().info)
                                        .hover(|h| h.bg(cx.theme().info.opacity(0.16)))
                                        .text_size(type_scale::BODY)
                                        .on_click(ui::ws_click(&self.ws, move |w, cx| {
                                            if !ready {
                                                w.select_section(
                                                    crate::preferences::SidebarSection::Toolchains,
                                                    cx,
                                                );
                                            } else if !busy
                                                && let Some(id) = pid_jump
                                            {
                                                w.run_project_workflow(
                                                    id,
                                                    tekmor_core::stm32_workflow::WorkflowAction::Build,
                                                    None,
                                                    None,
                                                    cx,
                                                );
                                            }
                                        }))
                                        .child(l10n::tr(if ready {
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
                                        .project_id
                                        .and_then(|pid| w.project(pid))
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
                                                    .map_or_else(String::new, |ts| format!("{ts}  "))
                                            } else {
                                                String::new()
                                            };
                                            let full = format!("{ts_prefix}{}", line.text);
                                            let highlights = build_line_highlights(
                                                line,
                                                ts_prefix.len(),
                                                &tab.search_results.matches,
                                                tab.selected_match.as_ref(),
                                                cx,
                                            );
                                            let diag =
                                                tab.diagnostic_for_line(ix, project_root.as_ref());

                                            h_flex()
                                                .id(("con-line", ix))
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
                                                        div()
                                                            .id(("diag-open", ix))
                                                            .px(px(4.))
                                                            .rounded(px(4.))
                                                            .cursor_pointer()
                                                            .text_color(cx.theme().info)
                                                            .hover(|h| h.bg(cx.theme().accent))
                                                            .on_click(move |_, _, cx| {
                                                                cx.reveal_path(&path);
                                                            })
                                                            .child(
                                                                icon(IconName::ExternalLink)
                                                                    .size(px(12.)),
                                                            ),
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
                    }),
            )
    }
}
