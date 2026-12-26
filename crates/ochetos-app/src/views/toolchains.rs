use super::PanelAnimation;
use crate::components::console_viewport::ConsoleViewport;
use crate::theme::icon;
use crate::theme::type_scale;
use crate::ui;
use crate::workspace::output::ConsoleKind;
use crate::workspace::{PendingToolchainModal, Workspace};
use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::separator::Separator;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme, Disableable as _, ResizableState, Selectable as _, Sizable as _, StyledExt as _,
    h_flex, resizable_panel, v_flex, v_resizable,
};
use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, Div, Entity, IntoElement, Render, Subscription,
    Window, div, prelude::*, px,
};
use ochetos_core::cube_bundles::{CubeBundle, CubeToolStatus};
use ochetos_core::cube_cli::CubeCLI;
use ochetos_core::l10n;

pub struct ToolchainsView {
    ws: Entity<Workspace>,
    console: Entity<ConsoleViewport>,
    split_state: Entity<ResizableState>,
    log_open: bool,
    log_height: f32,
    log_animation: PanelAnimation,
    last_tool_op_seq: u64,
    _sub: Subscription,
}

impl ToolchainsView {
    pub fn new(ws: Entity<Workspace>, window: &mut Window, cx: &mut Context<'_, Self>) -> Self {
        let console =
            cx.new(|cx| ConsoleViewport::new(ConsoleKind::ToolLog, None, ws.clone(), window, cx));
        let split_state = cx.new(|_| ResizableState::default());
        let last_tool_op_seq = ws.read(cx).tool_op_seq;
        let sub = cx.observe(&ws, |this, ws, cx| {
            let seq = ws.read(cx).tool_op_seq;
            if seq != this.last_tool_op_seq {
                this.last_tool_op_seq = seq;
                this.log_open = true;
            }
            cx.notify();
        });
        Self {
            ws,
            console,
            split_state,
            log_open: false,
            log_height: 220.,
            log_animation: PanelAnimation::new(false),
            last_tool_op_seq,
            _sub: sub,
        }
    }

    /// Keep log commands scoped to this page, even with an open project.
    pub(super) fn bind_actions(root: Div, view: &Entity<Self>, ws: &Entity<Workspace>) -> Div {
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
            find.update(cx, |view, cx| view.find(false, window, cx));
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

    fn find(&mut self, toggle: bool, window: &mut Window, cx: &mut Context<'_, Self>) {
        if !self.log_open {
            self.log_open = true;
            cx.notify();
        }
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

    fn render_log_header(&self, cx: &Context<'_, Self>) -> impl IntoElement + use<> {
        let ws = self.ws.read(cx);
        let find_open = ws.tool_log.find_open;
        let installing = ws
            .active_task
            .as_ref()
            .is_some_and(|t| t.owner.is_none() && t.blocks_quit);
        let ws_copy = self.ws.clone();
        let this = cx.entity();
        let this_toggle = cx.entity();
        let log_open = self.log_open;

        h_flex()
            .id("tools-log-header")
            .w_full()
            .h(px(32.))
            .flex_shrink_0()
            .px(px(12.))
            .items_center()
            .justify_between()
            .bg(cx.theme().sidebar)
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .items_center()
                    .gap(px(6.))
                    .child(if installing {
                        Spinner::new()
                            .xsmall()
                            .color(cx.theme().info)
                            .into_any_element()
                    } else {
                        icon(IconName::SquareTerminal)
                            .size(px(14.))
                            .text_color(cx.theme().muted_foreground)
                            .into_any_element()
                    })
                    .child(
                        div()
                            .text_size(type_scale::CONTROL)
                            .font_semibold()
                            .text_color(cx.theme().secondary_foreground)
                            .child(l10n::tr("tools.output.title")),
                    ),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        ui::icon_button(
                            "tool-log-find",
                            IconName::Search,
                            l10n::tr("action.searchActiveConsole"),
                        )
                        .small()
                        .selected(find_open && log_open)
                        .toggled(find_open && log_open)
                        .on_click(move |_, window, cx| {
                            this.update(cx, |v, cx| v.find(true, window, cx));
                        }),
                    )
                    .child(
                        Button::new("tool-log-copy-all")
                            .ghost()
                            .xsmall()
                            .icon(icon(IconName::Copy))
                            .label(l10n::tr("console.copyAll"))
                            .on_click(move |_, _, cx| {
                                let text =
                                    ws_copy.read(cx).tool_log.buffer.transcript().to_string();
                                cx.write_to_clipboard(ClipboardItem::new_string(text));
                            }),
                    )
                    .child(
                        Button::new("tool-log-clear")
                            .ghost()
                            .xsmall()
                            .icon(icon(IconName::Trash))
                            .label(l10n::tr("action.clearActiveConsole"))
                            .on_click(ui::ws_click(&self.ws, |w, cx| {
                                w.tool_log.clear();
                                cx.notify();
                            })),
                    )
                    .child(
                        ui::icon_button(
                            "tool-log-toggle",
                            if log_open {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronUp
                            },
                            l10n::tr(if log_open {
                                "tools.output.collapse"
                            } else {
                                "tools.output.expand"
                            }),
                        )
                        .small()
                        .on_click(move |_, _, cx| {
                            this_toggle.update(cx, |v, cx| {
                                v.log_open = !v.log_open;
                                cx.notify();
                            });
                        }),
                    ),
            )
    }
}

impl Render for ToolchainsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let log_fraction = self.log_animation.fraction(self.log_open, window, cx);
        let animating = self.log_animation.transition.is_some();
        let ws = self.ws.read(cx);
        let busy = ws.busy();
        let all_ready = ws.cube_cli.is_some()
            && ws.tool_status.as_ref().is_some_and(|status| {
                status.build_issue.is_none() && status.programmer_issue.is_none()
            });
        let install_label = if ws.cube_cli.is_none() {
            l10n::tr("tools.action.installAll")
        } else {
            l10n::tr("tools.action.installMissing")
        };

        let actions = h_flex()
            .items_center()
            .gap(px(5.))
            .child(if all_ready {
                ui::outline_tag(Tag::success(), l10n::tr("tools.status.allInstalled"))
                    .into_any_element()
            } else {
                Button::new("tools-prepare-btn")
                    .primary()
                    .small()
                    .icon(icon(IconName::Download))
                    .label(install_label)
                    .tooltip(l10n::tr("help.installMissingTools"))
                    .disabled(busy)
                    .on_click(ui::ws_click(&self.ws, Workspace::prepare_all_tools))
                    .into_any_element()
            })
            .child(
                ui::icon_button(
                    "tools-refresh-btn",
                    IconName::RefreshCw,
                    l10n::tr("help.refreshTools"),
                )
                .disabled(busy)
                .on_click(ui::ws_click(&self.ws, |w, cx| {
                    w.refresh_tool_status(cx);
                    w.refresh_online_bundles(cx);
                })),
            );

        let upper = render_sections(ws, &self.ws, cx);
        let log_header = self.render_log_header(cx);
        let body: AnyElement = if animating {
            let body_h = (self.log_height - 32.).max(88.);
            v_flex()
                .size_full()
                .child(div().flex_1().overflow_hidden().child(upper))
                .child(
                    v_flex()
                        .flex_shrink_0()
                        .w_full()
                        .bg(cx.theme().background)
                        .child(log_header)
                        .child(
                            div()
                                .w_full()
                                .h(px(body_h * log_fraction))
                                .overflow_hidden()
                                .child(
                                    v_flex()
                                        .w_full()
                                        .h(px(body_h))
                                        .child(Separator::horizontal())
                                        .child(
                                            div()
                                                .flex_1()
                                                .overflow_hidden()
                                                .child(self.console.clone()),
                                        ),
                                ),
                        ),
                )
                .into_any_element()
        } else if self.log_open {
            let this_resize = cx.entity();
            let log_panel = v_flex()
                .id("tools-log-panel")
                .size_full()
                .bg(cx.theme().background)
                .child(log_header)
                .child(Separator::horizontal())
                .child(div().flex_1().overflow_hidden().child(self.console.clone()));
            v_resizable("toolchains-split")
                .with_state(&self.split_state)
                .on_resize(move |state, _, cx| {
                    if let Some(height) = state.read(cx).sizes().get(1).copied() {
                        this_resize.update(cx, |v, _| {
                            v.log_height = f32::from(height).clamp(120., 600.);
                        });
                    }
                })
                .child(
                    resizable_panel()
                        .size_range(px(180.)..px(10000.))
                        .child(upper),
                )
                .child(
                    resizable_panel()
                        .size(px(self.log_height))
                        .size_range(px(120.)..px(600.))
                        .child(log_panel),
                )
                .into_any_element()
        } else {
            v_flex()
                .size_full()
                .child(div().flex_1().overflow_hidden().child(upper))
                .child(log_header)
                .into_any_element()
        };

        ui::page(l10n::tr("sidebar.tools"), actions, body, cx)
    }
}

fn render_sections(ws: &Workspace, ws_entity: &Entity<Workspace>, cx: &App) -> AnyElement {
    let busy = ws.busy();
    ui::list_page("toolchains-scroll", cx, |mut c| {
        if ws.cube_cli.is_none() {
            c = c.child(ui::action_banner(
                cx.theme().warning,
                cx.theme().yellow_light,
                h_flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(type_scale::BODY)
                    .child(
                        icon(IconName::Download)
                            .size(px(16.))
                            .text_color(cx.theme().warning),
                    )
                    .child(l10n::tr("tools.setup.banner")),
                Some(
                    Button::new("install-all-banner-btn")
                        .primary()
                        .small()
                        .disabled(busy)
                        .label(l10n::tr("tools.action.installAll"))
                        .on_click(ui::ws_click(ws_entity, Workspace::prepare_all_tools))
                        .into_any_element(),
                ),
                cx,
            ));
            let default_bundles: Vec<CubeBundle> = CubeCLI::default_build_bundles()
                .into_iter()
                .chain(CubeCLI::default_programmer_bundles())
                .collect();
            let rows = render_bundle_rows(&default_bundles, &[], ws, ws_entity, busy, cx);
            return c.child(ui::list_section("tools.section.bundles", cx).children(rows));
        }

        if let Some(status) = ws.tool_status.as_ref() {
            c = render_status_sections(c, status, ws, ws_entity, busy, cx);
        } else {
            let default_bundles: Vec<CubeBundle> = CubeCLI::default_build_bundles()
                .into_iter()
                .chain(CubeCLI::default_programmer_bundles())
                .collect();
            let rows = render_bundle_rows(&default_bundles, &[], ws, ws_entity, busy, cx);
            c = c.child(ui::list_section("tools.section.bundles", cx).children(rows));
        }
        c
    })
    .into_any_element()
}

fn render_bundle_rows(
    bundles: &[CubeBundle],
    previous_bundles: &[CubeBundle],
    ws: &Workspace,
    ws_entity: &Entity<Workspace>,
    busy: bool,
    cx: &App,
) -> Vec<AnyElement> {
    bundles
        .iter()
        .map(|bundle| {
            let online = ws.online_bundles.get(&bundle.name).filter(|o| {
                bundle.installed && CubeCLI::is_newer_version(&o.version, &bundle.version)
            });
            let prev = previous_bundles.iter().find(|p| p.name == bundle.name);
            let tags = if bundle.installed {
                Vec::new()
            } else {
                vec![
                    ui::outline_tag(Tag::warning(), l10n::tr("tools.status.pending"))
                        .into_any_element(),
                ]
            };
            let subtitle = if bundle.installed {
                format!("{} · {}", bundle.version, bundle.platform)
            } else {
                String::new()
            };
            let actions = h_flex()
                .items_center()
                .gap(px(6.))
                .when_some(online, |act, o| {
                    let target_ver = o.version.clone();
                    let bundle_upd = bundle.clone();
                    act.child(
                        Button::new(format!("bundle-upd-{}", bundle.name))
                            .primary()
                            .small()
                            .disabled(busy)
                            .label(l10n::tr_args(
                                "tools.bundle.updateVersion",
                                &[&bundle.version, &o.version],
                            ))
                            .on_click(ui::ws_click(ws_entity, move |w, cx| {
                                w.request_bundle_update(&bundle_upd, &target_ver, cx);
                            })),
                    )
                })
                .when_some(prev.cloned(), |act, prev_b| {
                    let cur_b = bundle.clone();
                    let prev_ver = prev_b.version.clone();
                    act.child(
                        Button::new(format!("bundle-restore-{}", bundle.name))
                            .outline()
                            .small()
                            .disabled(busy)
                            .label(l10n::tr_args("tools.restore.action", &[&prev_ver]))
                            .on_click(ui::ws_click(ws_entity, move |w, cx| {
                                w.pending_toolchain_modal =
                                    Some(PendingToolchainModal::RestoreBundle {
                                        previous: prev_b.clone(),
                                        current: cur_b.clone(),
                                    });
                                cx.notify();
                            })),
                    )
                })
                .when(bundle.installed, |act| {
                    let bundle_name = bundle.name.clone();
                    let reveal_path = bundle.path.clone();
                    let ws_menu = ws_entity.clone();
                    act.child(
                        ui::icon_button(
                            format!("bundle-actions-{}", bundle.name),
                            IconName::Ellipsis,
                            l10n::tr("action.more"),
                        )
                        .small()
                        .dropdown_menu(move |mut menu, _, _| {
                            if let Some(path) = reveal_path.clone() {
                                menu = menu
                                    .item(
                                        PopupMenuItem::new(l10n::tr("tools.action.reveal"))
                                            .icon(IconName::FolderOpen)
                                            .on_click(move |_, _, cx| cx.reveal_path(&path)),
                                    )
                                    .separator();
                            }
                            let name_for_menu = bundle_name.clone();
                            menu.item(
                                ui::menu_item(
                                    l10n::tr("tools.action.uninstall"),
                                    busy,
                                    &ws_menu,
                                    move |w, cx| {
                                        let Some(status) = w.tool_status.as_ref() else {
                                            return;
                                        };
                                        let versions: Vec<CubeBundle> = status
                                            .installed_versions
                                            .iter()
                                            .filter(|b| b.name == name_for_menu)
                                            .cloned()
                                            .collect();
                                        if versions.is_empty() {
                                            return;
                                        }
                                        w.pending_toolchain_modal =
                                            Some(PendingToolchainModal::UninstallBundle {
                                                name: name_for_menu.clone(),
                                                versions,
                                            });
                                        cx.notify();
                                    },
                                )
                                .danger(),
                            )
                        }),
                    )
                });
            ui::titled_row(
                format!("bundle-row-{}", bundle.name),
                bundle.name.clone(),
                tags,
                subtitle,
                None,
                actions,
                cx,
            )
            .into_any_element()
        })
        .collect()
}

fn render_status_sections(
    container: Div,
    status: &CubeToolStatus,
    ws: &Workspace,
    ws_entity: &Entity<Workspace>,
    busy: bool,
    cx: &App,
) -> Div {
    let all_bundles: Vec<CubeBundle> = status
        .build_bundles
        .iter()
        .chain(&status.programmer_bundles)
        .cloned()
        .collect();
    let bundle_rows = render_bundle_rows(
        &all_bundles,
        &status.previous_bundles,
        ws,
        ws_entity,
        busy,
        cx,
    );

    container
        .when_some(status.build_issue.clone(), |d, issue| {
            d.child(Alert::warning("tools-build-issue", issue).small())
        })
        .when_some(status.programmer_issue.clone(), |d, issue| {
            d.child(Alert::warning("tools-prog-issue", issue).small())
        })
        .when(!status.obsolete_bundles.is_empty(), |d| {
            let obs: Vec<CubeBundle> = status.obsolete_bundles.clone();
            let msg = l10n::tr_plural("tools.obsolete.message", obs.len());
            d.child(ui::action_banner(
                cx.theme().border,
                cx.theme().sidebar,
                div()
                    .text_size(type_scale::BODY)
                    .text_color(cx.theme().foreground)
                    .child(msg),
                Some(
                    Button::new("review-obsolete-btn")
                        .outline()
                        .small()
                        .disabled(busy)
                        .label(l10n::tr("tools.action.reviewOldVersions"))
                        .on_click(ui::ws_click(ws_entity, move |w, cx| {
                            w.pending_toolchain_modal =
                                Some(PendingToolchainModal::RemoveObsolete {
                                    bundles: obs.clone(),
                                });
                            cx.notify();
                        }))
                        .into_any_element(),
                ),
                cx,
            ))
        })
        .child(ui::list_section("tools.section.bundles", cx).children(bundle_rows))
}
