use crate::components::console_viewport::ConsoleViewport;
use crate::components::serial_composer::SerialComposer;
use crate::components::terminal::ProjectTerminalView;
use crate::theme::icon;
use crate::theme::type_scale;
use crate::ui;
use crate::workspace::Target;
use crate::workspace::Workspace;
use crate::workspace::output::ConsoleKind;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::separator::Separator;
use gpui_kit::component::{
    ActiveTheme, Disableable as _, ResizableState, Selectable as _, Sizable as _, StyledExt as _,
    h_flex, h_resizable, resizable_panel, v_flex, v_resizable,
};
use gpui_kit::{
    AnyElement, App, Bounds, ClipboardItem, Context, Div, Entity, IntoElement, MouseButton, Pixels,
    Point, Render, Subscription, Window, div, prelude::*, px, relative,
};
use ochetos_core::l10n;
use ochetos_workbench::layout::{Axis as SplitAxis, ConsolePane, Destination, Edge, Group, Node};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

const TAB_BAR_HEIGHT: f32 = 32.;

#[derive(Clone, Copy, Debug)]
struct DraggedConsolePane {
    pane: ConsolePane,
}

struct DraggedTabPreview {
    pane: ConsolePane,
}

impl Render for DraggedTabPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let (_, title, icon_name) = pane_meta(self.pane);
        h_flex()
            .items_center()
            .gap(px(6.))
            .h(px(28.))
            .px(px(10.))
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(cx.theme().drag_border)
            .bg(cx.theme().background)
            .text_size(type_scale::CONTROL)
            .text_color(cx.theme().foreground)
            .child(icon(icon_name).size(px(14.)).text_color(cx.theme().primary))
            .child(title)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DropPreview {
    destination: Destination,
    in_tab_bar: bool,
}

fn pane_meta(pane: ConsolePane) -> (&'static str, String, IconName) {
    match pane {
        ConsolePane::BuildLog => ("build", l10n::tr("pane.buildLog"), IconName::FileText),
        ConsolePane::Serial => ("serial", l10n::tr("pane.serial"), IconName::Cable),
        ConsolePane::Terminal => (
            "terminal",
            l10n::tr("pane.terminal"),
            IconName::SquareTerminal,
        ),
    }
}

fn pane_tool_button(
    id: impl Into<gpui_kit::ElementId>,
    icon_name: IconName,
    label: String,
) -> gpui_kit::component::button::Button {
    ui::icon_button(id, icon_name, label).small()
}

fn pane_menu_button(id: impl Into<gpui_kit::ElementId>, label: String) -> Button {
    Button::new(id)
        .ghost()
        .small()
        .dropdown_caret(true)
        .accessibility_label(label.clone())
        .tooltip(label)
}

fn pane_tool_separator() -> Div {
    div().mx(px(2.)).h(px(14.)).child(Separator::vertical())
}

fn drop_bar(cx: &App) -> Div {
    div()
        .absolute()
        .left_0()
        .top_0()
        .bottom_0()
        .w(px(2.))
        .bg(cx.theme().drag_border)
}

fn drop_destination_for_point(
    group_id: Uuid,
    position: Point<Pixels>,
    bounds: Bounds<Pixels>,
) -> Destination {
    let width = f32::from(bounds.size.width).max(1.0);
    let height = f32::from(bounds.size.height).max(1.0);
    let rx = ((f32::from(position.x) - f32::from(bounds.origin.x)) / width).clamp(0.0, 1.0);
    let ry = ((f32::from(position.y) - f32::from(bounds.origin.y)) / height).clamp(0.0, 1.0);

    let (dist, edge) = [
        (1.0 - rx, Edge::Right),
        (ry, Edge::Top),
        (1.0 - ry, Edge::Bottom),
    ]
    .into_iter()
    .fold((rx, Edge::Left), |best, item| {
        if item.0.total_cmp(&best.0).is_lt() {
            item
        } else {
            best
        }
    });

    if dist > 0.25 {
        Destination::Tabs {
            group_id,
            before: None,
        }
    } else {
        Destination::Split { group_id, edge }
    }
}

fn collect_splits(node: &Node, out: &mut Vec<(Uuid, f32)>) {
    if let Node::Split(split) = node {
        out.push((split.id, split.fraction as f32));
        collect_splits(&split.first, out);
        collect_splits(&split.second, out);
    }
}

pub struct WorkbenchView {
    target: Target,
    ws: Entity<Workspace>,
    build_console: Option<Entity<ConsoleViewport>>,
    serial_console: Option<Entity<ConsoleViewport>>,
    serial_composer: Option<Entity<SerialComposer>>,
    terminal: Option<Entity<ProjectTerminalView>>,
    split_states: HashMap<Uuid, Entity<ResizableState>>,
    restored_splits: HashSet<Uuid>,
    drop_preview: Option<DropPreview>,
    _sub: Subscription,
}

impl WorkbenchView {
    pub fn new(
        target: Target,
        ws: Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let build_console = (target != Target::Serial).then(|| {
            cx.new(|cx| {
                ConsoleViewport::new(ConsoleKind::Build, Some(target), ws.clone(), window, cx)
            })
        });
        let serial_console = (target != Target::Flash).then(|| {
            cx.new(|cx| {
                ConsoleViewport::new(ConsoleKind::Serial, Some(target), ws.clone(), window, cx)
            })
        });
        let serial_composer = serial_console
            .as_ref()
            .map(|_| cx.new(|cx| SerialComposer::new(target, ws.clone(), window, cx)));
        let terminal = match target {
            Target::Project(id) => {
                Some(cx.new(|cx| ProjectTerminalView::new(id, ws.clone(), window, cx)))
            }
            _ => None,
        };
        let sub = cx.observe(&ws, |this, ws, cx| {
            if ws.read(cx).active_target() == Some(this.target) {
                cx.notify();
            }
        });

        Self {
            target,
            ws,
            build_console,
            serial_console,
            serial_composer,
            terminal,
            split_states: HashMap::new(),
            restored_splits: HashSet::new(),
            drop_preview: None,
            _sub: sub,
        }
    }

    /// Bind find and clear to the visible workbench only.
    pub fn bind_actions(root: Div, view: &Entity<Self>) -> Div {
        use crate::workspace::commands;
        let find = view.clone();
        let next = view.clone();
        let prev = view.clone();
        let clear = view.clone();
        root.on_action(move |_: &commands::FindInConsole, window, cx| {
            find.update(cx, |wb, cx| {
                wb.search_pane(wb.ws.read(cx).active_pane(), false, window, cx);
            });
        })
        .on_action(move |_: &commands::FindNextMatch, window, cx| {
            next.update(cx, |wb, cx| {
                wb.step_pane_match(wb.ws.read(cx).active_pane(), true, window, cx);
            });
        })
        .on_action(move |_: &commands::FindPrevMatch, window, cx| {
            prev.update(cx, |wb, cx| {
                wb.step_pane_match(wb.ws.read(cx).active_pane(), false, window, cx);
            });
        })
        .on_action(move |_: &commands::ClearActiveConsole, _, cx| {
            clear.update(cx, |wb, cx| {
                wb.clear_pane(wb.ws.read(cx).active_pane(), cx);
            });
        })
    }

    fn search_pane(&self, pane: ConsolePane, toggle: bool, window: &mut Window, cx: &mut App) {
        if pane == ConsolePane::Terminal {
            if let Some(term) = &self.terminal {
                term.update(cx, |term, cx| term.find(toggle, window, cx));
            }
            return;
        }
        let Some(kind) = ConsoleKind::from_pane(pane) else {
            return;
        };
        let console = if pane == ConsolePane::Serial {
            &self.serial_console
        } else {
            &self.build_console
        };
        let pid = self.target;
        let open = self.ws.update(cx, |w, cx| {
            let tab = w.console_tab_mut(kind, Some(pid))?;
            let open = tab.open_find(toggle);
            cx.notify();
            Some(open)
        });
        if open == Some(true)
            && let Some(console) = console
        {
            console.update(cx, |view, cx| view.focus_find(window, cx));
        }
    }

    fn step_pane_match(&self, pane: ConsolePane, forward: bool, window: &mut Window, cx: &mut App) {
        if pane == ConsolePane::Terminal {
            if let Some(term) = &self.terminal {
                term.update(cx, |term, cx| {
                    if term.is_search_open() {
                        term.step_match(forward, cx);
                    } else if !term.search_query().is_empty() {
                        term.find(false, window, cx);
                        term.step_match(forward, cx);
                    }
                });
            }
            return;
        }
        let Some(kind) = ConsoleKind::from_pane(pane) else {
            return;
        };
        let pid = self.target;
        self.ws.update(cx, |w, cx| {
            if let Some(tab) = w.console_tab_mut(kind, Some(pid))
                && (tab.find_open || !tab.search_results.query.is_empty())
            {
                if !tab.find_open {
                    tab.open_find(false);
                }
                tab.step_match(forward);
                cx.notify();
            }
        });
    }

    fn clear_pane(&self, pane: ConsolePane, cx: &mut App) {
        let Some(kind) = ConsoleKind::from_pane(pane) else {
            return;
        };
        let pid = self.target;
        self.ws.update(cx, |w, cx| {
            if let Some(tab) = w.console_tab_mut(kind, Some(pid)) {
                tab.clear();
                if kind == ConsoleKind::Serial
                    && let Some(project) = w.monitor_mut(pid)
                {
                    project.session.reset_decoder();
                    project.session.total_rx_bytes = 0;
                    project.session.total_tx_bytes = 0;
                }
                cx.notify();
            }
        });
    }

    fn move_pane(
        &mut self,
        pane: ConsolePane,
        destination: Destination,
        cx: &mut Context<'_, Self>,
    ) {
        self.drop_preview = None;
        self.ws.update(cx, |w, cx| {
            if w.store
                .data_mut()
                .workbench_layout
                .move_pane(pane, destination)
            {
                w.save_preferences();
                cx.notify();
            }
        });
        cx.notify();
    }

    fn set_drop_preview(&mut self, preview: Option<DropPreview>, cx: &mut Context<'_, Self>) {
        if self.drop_preview != preview {
            self.drop_preview = preview;
            cx.notify();
        }
    }

    fn update_drag_preview(
        &mut self,
        dragged: ConsolePane,
        inside: bool,
        preview: DropPreview,
        cx: &mut Context<'_, Self>,
    ) {
        if inside {
            let valid = self
                .ws
                .read(cx)
                .store
                .data()
                .workbench_layout
                .can_move(dragged, preview.destination);
            self.set_drop_preview(valid.then_some(preview), cx);
        } else if self.drop_preview == Some(preview)
            || (!preview.in_tab_bar
                && self.drop_preview.is_some_and(|p| {
                    !p.in_tab_bar && p.destination.group_id() == preview.destination.group_id()
                }))
        {
            self.set_drop_preview(None, cx);
        }
    }

    fn render_pane_body(&self, pane: ConsolePane) -> AnyElement {
        match pane {
            ConsolePane::BuildLog => div()
                .size_full()
                .children(self.build_console.clone())
                .into_any_element(),
            ConsolePane::Serial => v_flex()
                .size_full()
                .child(
                    div()
                        .flex_1()
                        .overflow_hidden()
                        .children(self.serial_console.clone()),
                )
                .children(self.serial_composer.clone())
                .into_any_element(),
            ConsolePane::Terminal => div()
                .size_full()
                .children(self.terminal.clone())
                .into_any_element(),
        }
    }

    /// Compose console commands inside the owning page's toolbar.
    pub fn console_tools(view: &Entity<Self>, pane: ConsolePane, cx: &App) -> Div {
        view.read(cx).render_group_tools(pane, 0, view, cx)
    }

    fn render_group_tools(
        &self,
        selected: ConsolePane,
        gid: u64,
        entity: &Entity<Self>,
        cx: &App,
    ) -> Div {
        let ws = self.ws.read(cx);

        let mut tools = h_flex()
            .h_full()
            .px(px(6.))
            .flex_shrink_0()
            .items_center()
            .gap(px(4.));

        match selected {
            ConsolePane::BuildLog | ConsolePane::Serial => {
                let kind = if selected == ConsolePane::BuildLog {
                    ConsoleKind::Build
                } else {
                    ConsoleKind::Serial
                };
                let tab = ws.console_tab(kind, Some(self.target));
                let empty = tab.is_none_or(|t| t.buffer.transcript().is_empty());
                let find_open = tab.is_some_and(|t| t.find_open);
                let pid = self.target;
                let view = entity.clone();
                let clear = entity.clone();
                let owner = self.ws.clone();
                if selected == ConsolePane::Serial
                    && let Some(composer) = &self.serial_composer
                {
                    tools = tools
                        .child(composer.read(cx).controls(cx))
                        .child(pane_tool_separator());
                }
                tools = tools
                    .child(
                        pane_tool_button(
                            ("wb-find", gid),
                            IconName::Search,
                            l10n::tr("action.searchActiveConsole"),
                        )
                        .selected(find_open)
                        .toggled(find_open)
                        .on_click(move |_, window, cx| {
                            view.update(cx, |v, cx| v.search_pane(selected, true, window, cx));
                        }),
                    )
                    .child(
                        pane_tool_button(
                            ("wb-clear", gid),
                            IconName::Trash,
                            l10n::tr("action.clearActiveConsole"),
                        )
                        .disabled(empty)
                        .on_click(move |_, _, cx| {
                            clear.update(cx, |v, cx| v.clear_pane(selected, cx));
                        }),
                    )
                    .child(
                        pane_menu_button(
                            ("wb-more", gid),
                            l10n::tr(if selected == ConsolePane::Serial {
                                "serial.viewOptions"
                            } else {
                                "action.more"
                            }),
                        )
                        .dropdown_menu(move |mut menu, _, cx| {
                            for (copy, key) in
                                [(true, "console.copyAll"), (false, "console.export")]
                            {
                                let ws = owner.clone();
                                menu = menu.item(
                                    PopupMenuItem::new(l10n::tr(key)).disabled(empty).on_click(
                                        move |_, _, cx| {
                                            let Some(tab) =
                                                ws.read(cx).console_tab(kind, Some(pid))
                                            else {
                                                return;
                                            };
                                            let text = tab.buffer.transcript().to_string();
                                            if copy {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    text,
                                                ));
                                            } else {
                                                Workspace::export_log(&ws, text, cx);
                                            }
                                        },
                                    ),
                                );
                            }
                            if selected == ConsolePane::Serial {
                                menu = super::serial_composer::format_menu(
                                    menu.separator(),
                                    &owner,
                                    pid,
                                    true,
                                    cx,
                                );
                            }
                            menu
                        }),
                    );
            }
            ConsolePane::Terminal => {
                let Some(terminal) = &self.terminal else {
                    return tools;
                };
                let term = terminal.read(cx);
                let search_open = term.is_search_open();
                let term_search = terminal.clone();
                let term_output = terminal.clone();
                let term_restart = terminal.clone();

                tools = tools
                    .child(
                        pane_tool_button(
                            ("term-search-btn", gid),
                            IconName::Search,
                            l10n::tr("action.searchActiveConsole"),
                        )
                        .selected(search_open)
                        .toggled(search_open)
                        .on_click(move |_, window, cx| {
                            term_search.update(cx, |v, cx| v.find(true, window, cx));
                        }),
                    )
                    .child(
                        pane_tool_button(
                            ("term-read-output-btn", gid),
                            IconName::FileText,
                            l10n::tr("terminal.readOutput"),
                        )
                        .on_click(move |_, window, cx| {
                            ProjectTerminalView::open_output_snapshot_dialog(
                                &term_output,
                                window,
                                cx,
                            );
                        }),
                    )
                    .child(
                        pane_tool_button(
                            ("term-restart-btn", gid),
                            IconName::RotateCcw,
                            l10n::tr("terminal.restart"),
                        )
                        .on_click(move |_, _, cx| {
                            term_restart.update(cx, |v, cx| {
                                v.spawn_shell(cx);
                                cx.notify();
                            });
                        }),
                    );
            }
        }

        if !matches!(self.target, Target::Project(_)) {
            return tools;
        }
        let split = ws.store.data().workbench_layout.is_split();
        let split_tip = l10n::tr(if split {
            "action.unsplitConsole"
        } else {
            "action.splitConsole"
        });
        tools.child(pane_tool_separator()).child(
            pane_tool_button(("wb-split-btn", gid), IconName::Columns2, split_tip)
                .selected(split)
                .toggled(split)
                .on_click(ui::ws_click(&self.ws, Workspace::toggle_workbench_split)),
        )
    }

    fn render_group(&self, group: &Group, cx: &Context<'_, Self>) -> AnyElement {
        let ws = self.ws.read(cx);
        let active_pane = ws.store.data().workbench_layout.active_pane;
        let group_id = group.id;
        let gid_u64 = group_id.as_u128() as u64;
        let drop_preview = self.drop_preview.filter(|_| cx.has_active_drag());

        let tabs = group.tabs.iter().copied().map(|pane| {
            let (id_str, title, _) = pane_meta(pane);
            let selected = group.selected == pane;
            let focused_tab = selected && active_pane == pane;
            let owner = self.ws.clone();
            let terminal = self.terminal.clone();
            let this_move = cx.entity();
            let this_drop = cx.entity();
            let this_ctx = cx.entity();
            let ws_ctx = self.ws.clone();
            let tab_dest = Destination::Tabs {
                group_id,
                before: Some(pane),
            };
            let is_tab_drop_target = drop_preview
                == Some(DropPreview {
                    destination: tab_dest,
                    in_tab_bar: true,
                });

            h_flex()
                .id(id_str)
                .relative()
                .h(px(23.))
                .px(px(8.))
                .rounded(px(5.))
                .items_center()
                .flex_shrink_0()
                .cursor_pointer()
                .whitespace_nowrap()
                .text_size(type_scale::CONTROL)
                .text_color(cx.theme().secondary_foreground)
                .when(selected, |d| {
                    d.bg(cx
                        .theme()
                        .primary
                        .opacity(if focused_tab { 0.13 } else { 0.07 }))
                        .font_semibold()
                        .text_color(cx.theme().foreground)
                })
                .when(!selected, |d| {
                    d.hover(|h| h.bg(cx.theme().accent.opacity(0.45)))
                })
                .on_click(move |_, window, cx| {
                    owner.update(cx, |w, cx| w.show_pane(pane, cx));
                    if pane == ConsolePane::Terminal
                        && let Some(terminal) = &terminal
                    {
                        terminal.update(cx, |t, cx| t.focus_terminal(window, cx));
                    }
                })
                .on_drag(DraggedConsolePane { pane }, |drag, _, _, cx| {
                    cx.new(|_| DraggedTabPreview { pane: drag.pane })
                })
                .on_drag_move::<DraggedConsolePane>(move |ev, _, cx| {
                    let dragged = ev.drag(cx).pane;
                    let inside = ev.bounds.contains(&ev.event.position);
                    this_move.update(cx, |view, cx| {
                        view.update_drag_preview(
                            dragged,
                            inside,
                            DropPreview {
                                destination: tab_dest,
                                in_tab_bar: true,
                            },
                            cx,
                        );
                    });
                })
                .on_drop::<DraggedConsolePane>(move |dragged, _, cx| {
                    this_drop.update(cx, |view, cx| view.move_pane(dragged.pane, tab_dest, cx));
                })
                .context_menu(move |mut menu, _, cx| {
                    let layout = &ws_ctx.read(cx).store.data().workbench_layout;
                    for (label_key, edge) in [
                        ("workbench.splitLeft", Edge::Left),
                        ("workbench.splitRight", Edge::Right),
                        ("workbench.splitUp", Edge::Top),
                        ("workbench.splitDown", Edge::Bottom),
                    ] {
                        let dest = Destination::Split { group_id, edge };
                        let view = this_ctx.clone();
                        menu = menu.item(
                            PopupMenuItem::new(l10n::tr(label_key))
                                .disabled(!layout.can_move(pane, dest))
                                .on_click(move |_, _, cx| {
                                    view.update(cx, |v, cx| v.move_pane(pane, dest, cx));
                                }),
                        );
                    }
                    if layout.is_split() {
                        menu = menu.separator().item(ui::menu_item(
                            l10n::tr("workbench.merge"),
                            false,
                            &ws_ctx,
                            |w, cx| {
                                w.store.data_mut().workbench_layout.merge();
                                w.save_preferences();
                                cx.notify();
                            },
                        ));
                    }
                    menu
                })
                .when(is_tab_drop_target, |d| d.child(drop_bar(cx)))
                .child(title)
        });

        let trailing_dest = Destination::Tabs {
            group_id,
            before: None,
        };
        let is_trailing_drop = drop_preview
            == Some(DropPreview {
                destination: trailing_dest,
                in_tab_bar: true,
            });
        let this_trail_move = cx.entity();
        let this_trail_drop = cx.entity();

        let tab_bar = h_flex()
            .id(("wb-bar", gid_u64))
            .overflow_x_scroll()
            .pl(px(10.))
            .border_b_1()
            .border_color(cx.theme().border)
            .w_full()
            .h(px(TAB_BAR_HEIGHT))
            .flex_shrink_0()
            .items_stretch()
            .bg(cx.theme().tab_bar)
            .child(
                h_flex()
                    .id(("wb-tabs-strip", gid_u64))
                    .items_center()
                    .gap(px(2.))
                    .flex_shrink_0()
                    .children(tabs),
            )
            .child(
                div()
                    .id(("wb-tabs-tail", gid_u64))
                    .relative()
                    .flex_1()
                    .h_full()
                    .min_w(px(16.))
                    .on_drag_move::<DraggedConsolePane>(move |ev, _, cx| {
                        let dragged = ev.drag(cx).pane;
                        let inside = ev.bounds.contains(&ev.event.position);
                        this_trail_move.update(cx, |view, cx| {
                            view.update_drag_preview(
                                dragged,
                                inside,
                                DropPreview {
                                    destination: trailing_dest,
                                    in_tab_bar: true,
                                },
                                cx,
                            );
                        });
                    })
                    .on_drop::<DraggedConsolePane>(move |dragged, _, cx| {
                        this_trail_drop.update(cx, |view, cx| {
                            view.move_pane(dragged.pane, trailing_dest, cx);
                        });
                    })
                    .when(is_trailing_drop, |d| d.child(drop_bar(cx))),
            )
            .child(self.render_group_tools(group.selected, gid_u64, &cx.entity(), cx));

        let selected_pane = group.selected;
        let owner_focus = self.ws.clone();
        let this_body_move = cx.entity();
        let this_body_drop = cx.entity();
        let body_drop_overlay = drop_preview
            .filter(|p| !p.in_tab_bar && p.destination.group_id() == group_id)
            .map(|p| {
                let base = div()
                    .absolute()
                    .m(px(4.))
                    .rounded(cx.theme().radius)
                    .border_1()
                    .border_color(cx.theme().drag_border)
                    .bg(cx.theme().drop_target);
                match p.destination {
                    Destination::Split {
                        edge: Edge::Left, ..
                    } => base.top_0().bottom_0().left_0().w(relative(0.5)),
                    Destination::Split {
                        edge: Edge::Right, ..
                    } => base.top_0().bottom_0().right_0().w(relative(0.5)),
                    Destination::Split {
                        edge: Edge::Top, ..
                    } => base.left_0().right_0().top_0().h(relative(0.5)),
                    Destination::Split {
                        edge: Edge::Bottom, ..
                    } => base.left_0().right_0().bottom_0().h(relative(0.5)),
                    Destination::Tabs { .. } => base.inset_0(),
                }
            });

        let body = div()
            .id(("wb-group-body", gid_u64))
            .relative()
            .flex_1()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                if owner_focus
                    .read(cx)
                    .store
                    .data()
                    .workbench_layout
                    .active_pane
                    != selected_pane
                {
                    owner_focus.update(cx, |w, cx| w.show_pane(selected_pane, cx));
                }
            })
            .on_drag_move::<DraggedConsolePane>(move |ev, _, cx| {
                let dragged = ev.drag(cx).pane;
                let inside = ev.bounds.contains(&ev.event.position);
                let dest = drop_destination_for_point(group_id, ev.event.position, ev.bounds);
                this_body_move.update(cx, |view, cx| {
                    view.update_drag_preview(
                        dragged,
                        inside,
                        DropPreview {
                            destination: dest,
                            in_tab_bar: false,
                        },
                        cx,
                    );
                });
            })
            .on_drop::<DraggedConsolePane>(move |dragged, _, cx| {
                this_body_drop.update(cx, |view, cx| {
                    let dest = view
                        .drop_preview
                        .filter(|p| p.destination.group_id() == group_id)
                        .map_or(trailing_dest, |p| p.destination);
                    view.move_pane(dragged.pane, dest, cx);
                });
            })
            .child(self.render_pane_body(selected_pane))
            .when_some(body_drop_overlay, ParentElement::child);

        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .child(tab_bar)
            .child(body)
            .into_any_element()
    }

    fn render_layout(&self, node: &Node, cx: &mut Context<'_, Self>) -> AnyElement {
        match node {
            Node::Group(group) => self.render_group(group, cx),
            Node::Split(split) => {
                let id = split.id;
                let owner = self.ws.clone();
                let split_state = self.split_states.get(&id).cloned();
                let layout = match split.axis {
                    SplitAxis::Vertical => v_resizable(("wb-v", id.as_u128() as u64)),
                    SplitAxis::Horizontal => h_resizable(("wb-h", id.as_u128() as u64)),
                };
                layout
                    .when_some(split_state, |d, state| d.with_state(&state))
                    .on_resize(move |state, _, cx| {
                        if let [first, second] = state.read(cx).sizes().as_slice() {
                            let total = f32::from(*first + *second);
                            if total > 0.0 {
                                let fraction = f32::from(*first) / total;
                                owner.update(cx, |w, _| {
                                    w.store
                                        .data_mut()
                                        .workbench_layout
                                        .resize(id, fraction.into());
                                    w.save_preferences();
                                });
                            }
                        }
                    })
                    .child(
                        resizable_panel()
                            .size_range(px(110.)..px(10000.))
                            .child(self.render_layout(&split.first, cx)),
                    )
                    .child(
                        resizable_panel()
                            .size_range(px(110.)..px(10000.))
                            .child(self.render_layout(&split.second, cx)),
                    )
                    .into_any_element()
            }
        }
    }
}

impl Render for WorkbenchView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        if !cx.has_active_drag() && self.drop_preview.is_some() {
            self.drop_preview = None;
        }

        if !matches!(self.target, Target::Project(_)) {
            let pane = if self.target == Target::Serial {
                ConsolePane::Serial
            } else {
                ConsolePane::BuildLog
            };
            return v_flex()
                .size_full()
                .bg(cx.theme().background)
                .child(self.render_pane_body(pane));
        }
        let root_node = self.ws.read(cx).store.data().workbench_layout.root.clone();
        let mut live_splits = Vec::new();
        collect_splits(&root_node, &mut live_splits);
        let live_ids: HashSet<Uuid> = live_splits.iter().map(|(id, _)| *id).collect();
        self.split_states.retain(|id, _| live_ids.contains(id));
        self.restored_splits.retain(|id| live_ids.contains(id));

        for (split_id, fraction) in live_splits {
            let state = self
                .split_states
                .entry(split_id)
                .or_insert_with(|| cx.new(|_| ResizableState::default()))
                .clone();
            if self.restored_splits.insert(split_id) {
                cx.on_next_frame(window, move |_, window, cx| {
                    state.update(cx, |st, cx| {
                        let total = st.container_size();
                        if total > px(0.) && st.sizes().len() == 2 {
                            st.resize_panel(0, total * fraction, window, cx);
                        }
                    });
                });
            }
        }

        v_flex().size_full().bg(cx.theme().background).child(
            div()
                .flex_1()
                .overflow_hidden()
                .child(self.render_layout(&root_node, cx)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::drop_destination_for_point;
    use gpui_kit::{Bounds, point, px, size};
    use ochetos_workbench::layout::{Destination, Edge};
    use uuid::Uuid;

    #[test]
    fn drop_zones_classify_four_edges_and_center() {
        let gid = Uuid::new_v4();
        let bounds = Bounds::new(point(px(100.), px(200.)), size(px(400.), px(200.)));

        assert_eq!(
            drop_destination_for_point(gid, point(px(120.), px(300.)), bounds),
            Destination::Split {
                group_id: gid,
                edge: Edge::Left,
            }
        );
        assert_eq!(
            drop_destination_for_point(gid, point(px(480.), px(300.)), bounds),
            Destination::Split {
                group_id: gid,
                edge: Edge::Right,
            }
        );
        assert_eq!(
            drop_destination_for_point(gid, point(px(300.), px(210.)), bounds),
            Destination::Split {
                group_id: gid,
                edge: Edge::Top,
            }
        );
        assert_eq!(
            drop_destination_for_point(gid, point(px(300.), px(390.)), bounds),
            Destination::Split {
                group_id: gid,
                edge: Edge::Bottom,
            }
        );
        assert_eq!(
            drop_destination_for_point(gid, point(px(300.), px(300.)), bounds),
            Destination::Tabs {
                group_id: gid,
                before: None,
            }
        );
    }
}
