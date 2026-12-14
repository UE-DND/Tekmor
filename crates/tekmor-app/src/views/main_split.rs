use super::PanelAnimation;
use crate::preferences::{PreferencesStore, SidebarSection};
use crate::theme::type_scale;
use crate::theme::{self, CalloutKind, ui_font_family};
use crate::views::{
    devices, hardware_confirmation::HardwareConfirmationModal, option_bytes,
    project_detail::ProjectDetailView, settings::SettingsView, sidebar, status_bar, title_bar,
    tool_log::ToolLogView, toolchains,
};
use crate::workspace::{PendingToolchainModal, Workspace, commands};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::{DialogFooter, DialogId};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::separator::Separator;
use gpui_kit::component::{
    ActiveTheme, ResizableState, Sizable as _, WindowExt as _, h_resizable, resizable_panel, v_flex,
};
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, FocusHandle, IntoElement, Render, Subscription,
    TestSupportExt, Window, div, prelude::*, px,
};
use tekmor_core::l10n;
use tekmor_core::stm32_workflow::WorkflowAction;
use uuid::Uuid;

struct WorkspaceNotice;

pub struct MainSplitView {
    pub workspace: Entity<Workspace>,
    sidebar_state: Entity<ResizableState>,
    sidebar_visible: bool,
    sidebar_animation: PanelAnimation,
    detail_views: Vec<(Uuid, Entity<ProjectDetailView>)>,
    tool_log_view: Entity<ToolLogView>,
    settings_view: Entity<SettingsView>,
    hw_dialog_id: Option<DialogId>,
    ob_dialog_id: Option<DialogId>,
    tc_dialog_id: Option<DialogId>,
    last_notice_seq: u64,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

fn sync_dialog<T>(
    state: Option<T>,
    slot: &mut Option<DialogId>,
    window: &mut Window,
    cx: &mut App,
    open: impl FnOnce(T, &mut Window, &mut App) -> DialogId,
) {
    match (state, *slot) {
        (Some(val), None) => *slot = Some(open(val, window, cx)),
        (None, Some(id)) => {
            *slot = None;
            window.close_dialog_by_id(id, cx);
        }
        _ => {}
    }
}

impl MainSplitView {
    fn toggle_sidebar(&mut self, cx: &mut Context<'_, Self>) {
        self.sidebar_visible = !self.sidebar_visible;
        cx.notify();
    }

    pub fn new(store: PreferencesStore, window: &mut Window, cx: &mut Context<'_, Self>) -> Self {
        let workspace = cx.new(|cx| Workspace::initialize(store, cx));
        let sidebar_state = cx.new(|_| ResizableState::default());
        let tool_log_view = cx.new(|cx| ToolLogView::new(workspace.clone(), window, cx));
        let settings_view = cx.new(|cx| SettingsView::new(workspace.clone(), window, cx));
        let focus_handle = cx.focus_handle();
        let sub_ws = cx.observe_in(&workspace, window, |this, _, window, cx| {
            this.sync_overlays(window, cx);
            cx.notify();
        });
        focus_handle.focus(window, cx);
        let owner = workspace.downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            owner
                .update(cx, Workspace::prepare_for_quit)
                .unwrap_or(true)
        });
        let sub_app = cx.observe_window_appearance(window, |this, window, cx| {
            let prefs = this.workspace.read(cx).store.data();
            theme::apply_theme(prefs.appearance, prefs.text_scale, Some(window), cx);
        });
        cx.on_next_frame(window, |this, window, cx| {
            this.sync_overlays(window, cx);
        });

        Self {
            workspace,
            sidebar_state,
            sidebar_visible: true,
            sidebar_animation: PanelAnimation::new(true),
            detail_views: Vec::new(),
            tool_log_view,
            settings_view,
            hw_dialog_id: None,
            ob_dialog_id: None,
            tc_dialog_id: None,
            last_notice_seq: 0,
            focus_handle,
            _subscriptions: vec![sub_ws, sub_app],
        }
    }

    fn sync_overlays(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let this_weak = cx.weak_entity();
        let (pending_hw_headline, pending_ob, pending_tc, seq, notice) = {
            let ws = self.workspace.read(cx);
            let headline = ws.pending_confirmation.as_ref().map(|p| {
                l10n::tr(
                    if matches!(p.action, crate::workspace::PendingSafetyAction::EraseFlash) {
                        "sheet.erase.title"
                    } else {
                        "action.flashFirmware"
                    },
                )
            });
            (
                headline,
                ws.pending_option_bytes.clone(),
                ws.pending_toolchain_modal.clone(),
                ws.notice_seq,
                ws.status_notice.clone(),
            )
        };

        let ws_hw = self.workspace.clone();
        let weak_hw = this_weak.clone();
        sync_dialog(
            pending_hw_headline,
            &mut self.hw_dialog_id,
            window,
            cx,
            move |headline, window, cx| {
                let modal = cx.new(|cx| HardwareConfirmationModal::new(ws_hw.clone(), window, cx));
                window.open_dialog(cx, move |dialog, _, _| {
                    let ws_close = ws_hw.clone();
                    let weak = weak_hw.clone();
                    dialog
                        .title(headline.clone())
                        .width(px(460.))
                        .on_close(move |_, _, cx| {
                            let _ = weak.update(cx, |v, _| v.hw_dialog_id = None);
                            ws_close.update(cx, |w, cx| {
                                w.dismiss_confirmation(cx);
                                cx.notify();
                            });
                        })
                        .child(modal.clone())
                })
            },
        );

        let ws_ob = self.workspace.clone();
        let weak_ob = this_weak.clone();
        sync_dialog(
            pending_ob,
            &mut self.ob_dialog_id,
            window,
            cx,
            move |ob, window, cx| {
                option_bytes::open_option_bytes_dialog(
                    ob,
                    ws_ob,
                    move |cx| {
                        let _ = weak_ob.update(cx, |v, _| v.ob_dialog_id = None);
                    },
                    window,
                    cx,
                )
            },
        );

        let ws_tc = self.workspace.clone();
        sync_dialog(
            pending_tc,
            &mut self.tc_dialog_id,
            window,
            cx,
            move |modal, window, cx| {
                open_toolchain_modal(
                    &modal,
                    &ws_tc,
                    move |cx| {
                        let _ = this_weak.update(cx, |v, _| v.tc_dialog_id = None);
                    },
                    window,
                    cx,
                )
            },
        );

        if seq != self.last_notice_seq {
            self.last_notice_seq = seq;
            if let Some((kind, msg)) = notice {
                let note = match kind {
                    CalloutKind::Neutral => Notification::info(msg),
                    CalloutKind::Success => Notification::success(msg),
                    CalloutKind::Warning => Notification::warning(msg),
                    CalloutKind::Danger => Notification::error(msg),
                }
                .id::<WorkspaceNotice>();
                window.push_notification(note, cx);
            }
        }
    }

    fn project_detail_for(
        &mut self,
        id: Uuid,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Entity<ProjectDetailView> {
        if let Some((_, existing)) = self.detail_views.iter().find(|(pid, _)| *pid == id) {
            return existing.clone();
        }
        let ws = self.workspace.clone();
        let created = cx.new(|cx| ProjectDetailView::new(id, ws, window, cx));
        self.detail_views.push((id, created.clone()));
        created
    }

    fn workbench(&self, cx: &App) -> Option<Entity<crate::components::workbench::WorkbenchView>> {
        let pid = self.workspace.read(cx).visible_project()?.entry.id;
        Some(
            self.detail_views
                .iter()
                .find(|(id, _)| *id == pid)?
                .1
                .read(cx)
                .workbench
                .clone(),
        )
    }

    fn run_visible_workflow(&self, action: WorkflowAction, skip_nil: bool, cx: &mut App) {
        self.workspace.update(cx, |w, cx| {
            if let Some(id) = w
                .visible_project()
                .map(|p| p.entry.id)
                .filter(|id| !skip_nil || !id.is_nil())
            {
                w.run_project_workflow(id, action, None, None, cx);
            }
        });
    }

    fn step_console_match(&self, forward: bool, cx: &mut App) {
        if let Some(wb) = self.workbench(cx) {
            wb.update(cx, |wb, cx| wb.change_match(forward, cx));
        } else if self.workspace.read(cx).active_section == SidebarSection::ToolLog {
            self.workspace.update(cx, |w, cx| {
                w.tool_log.step_match(forward);
                cx.notify();
            });
        }
    }

    fn bind_actions(this: Div, cx: &Context<'_, Self>) -> Div {
        this.on_action(cx.listener(|v, _: &commands::OpenProject, _, cx| {
            Workspace::choose_path(&v.workspace, true, cx, Workspace::add_project);
        }))
        .on_action(cx.listener(|v, _: &commands::BuildProject, _, cx| {
            v.run_visible_workflow(WorkflowAction::Build, true, cx);
        }))
        .on_action(cx.listener(|v, _: &commands::BuildAndFlash, _, cx| {
            v.run_visible_workflow(WorkflowAction::Run, true, cx);
        }))
        .on_action(cx.listener(|v, _: &commands::ResetTarget, _, cx| {
            v.run_visible_workflow(WorkflowAction::ResetTarget, false, cx);
        }))
        .on_action(cx.listener(|v, _: &commands::ToggleSerialMonitor, _, cx| {
            v.workspace.update(cx, |w, cx| {
                if let Some(p) = w.visible_project() {
                    let id = p.entry.id;
                    w.show_pane(tekmor_workbench::layout::ConsolePane::Serial, cx);
                    w.toggle_serial_monitor(id, cx);
                }
            });
        }))
        .on_action(cx.listener(|v, _: &commands::FindInConsole, window, cx| {
            if let Some(wb) = v.workbench(cx) {
                wb.update(cx, |wb, cx| wb.search(false, window, cx));
            } else if v.workspace.read(cx).active_section == SidebarSection::ToolLog {
                v.tool_log_view
                    .update(cx, |log, cx| log.find(false, window, cx));
            }
        }))
        .on_action(cx.listener(|v, _: &commands::FindNextMatch, _, cx| {
            v.step_console_match(true, cx);
        }))
        .on_action(cx.listener(|v, _: &commands::FindPrevMatch, _, cx| {
            v.step_console_match(false, cx);
        }))
        .on_action(cx.listener(|v, _: &commands::ClearActiveConsole, _, cx| {
            if let Some(wb) = v.workbench(cx) {
                wb.update(cx, |wb, cx| wb.clear(cx));
            } else if v.workspace.read(cx).active_section == SidebarSection::ToolLog {
                v.workspace.update(cx, |w, cx| {
                    w.tool_log.clear();
                    cx.notify();
                });
            }
        }))
        .on_action(cx.listener(|v, _: &commands::StopWorkflow, _, cx| {
            v.workspace.update(cx, Workspace::stop_active_task);
        }))
        .on_action(cx.listener(|v, _: &commands::ToggleSidebar, _, cx| {
            v.toggle_sidebar(cx);
        }))
        .on_action(cx.listener(|v, _: &commands::ToggleInspector, _, cx| {
            v.workspace.update(cx, Workspace::toggle_inspector);
        }))
        .on_action(cx.listener(|v, _: &commands::ToggleWorkbench, _, cx| {
            v.workspace.update(cx, Workspace::toggle_workbench_split);
        }))
        .on_action(cx.listener(|v, _: &commands::OpenSettings, _, cx| {
            v.workspace.update(cx, |w, cx| {
                w.select_section(SidebarSection::Settings, cx);
            });
        }))
        .on_action(cx.listener(|v, _: &commands::QuitApp, _, cx| {
            let allow = v.workspace.update(cx, Workspace::prepare_for_quit);
            if allow {
                cx.quit();
            }
        }))
    }
}

fn open_toolchain_modal(
    modal: &PendingToolchainModal,
    ws_entity: &Entity<Workspace>,
    on_closed: impl Fn(&mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> DialogId {
    let (title, body, confirm_label, danger) = match modal {
        PendingToolchainModal::GccMajorUpgrade {
            target_version,
            current_major,
            new_major,
            ..
        } => (
            l10n::tr("tools.confirmMajorGCC.title"),
            l10n::tr_args(
                "tools.confirmMajorGCC.message",
                &[
                    &current_major.to_string(),
                    &new_major.to_string(),
                    target_version,
                ],
            ),
            l10n::tr("tools.action.update"),
            false,
        ),
        PendingToolchainModal::RestoreBundle { previous, current } => (
            l10n::tr_args("tools.restore.title", &[&previous.name]),
            l10n::tr_args(
                "tools.restore.message",
                &[&previous.name, &previous.version, &current.version],
            ),
            l10n::tr("tools.action.repair"),
            false,
        ),
        PendingToolchainModal::RemoveObsolete { bundles } => (
            l10n::tr("tools.obsolete.confirmTitle"),
            l10n::tr_args(
                "tools.obsolete.confirmMessage",
                &[&bundles
                    .iter()
                    .map(|b| format!("{}@{}", b.name, b.version))
                    .collect::<Vec<_>>()
                    .join(", ")],
            ),
            l10n::tr("tools.action.removeOldVersions"),
            true,
        ),
    };

    let on_closed = std::rc::Rc::new(on_closed);
    let ws_entity = ws_entity.clone();
    window.open_dialog(cx, move |dialog, _, cx| {
        let ws_close = ws_entity.clone();
        let ws_cancel = ws_entity.clone();
        let ws_ok = ws_entity.clone();
        let on_closed = on_closed.clone();

        let confirm_btn = Button::new("tc-modal-confirm")
            .small()
            .label(confirm_label.clone())
            .map(|btn| if danger { btn.danger() } else { btn.primary() })
            .on_click(move |_, window, cx| {
                ws_ok.update(cx, |w, cx| {
                    let Some(m) = w.pending_toolchain_modal.take() else {
                        return;
                    };
                    match m {
                        PendingToolchainModal::GccMajorUpgrade {
                            name,
                            target_version,
                            ..
                        } => w.execute_bundle_update(name, target_version, cx),
                        PendingToolchainModal::RestoreBundle { previous, current } => {
                            w.execute_restore_bundle(previous, current, cx);
                        }
                        PendingToolchainModal::RemoveObsolete { bundles } => {
                            w.execute_remove_obsolete(bundles, cx);
                        }
                    }
                });
                window.close_dialog(cx);
            });

        dialog
            .title(title.clone())
            .width(px(440.))
            .on_close(move |_, _, cx| {
                on_closed(cx);
                ws_close.update(cx, |w, cx| {
                    if w.pending_toolchain_modal.take().is_some() {
                        cx.notify();
                    }
                });
            })
            .child(
                v_flex()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(type_scale::BODY)
                            .text_color(cx.theme().secondary_foreground)
                            .child(body.clone()),
                    )
                    .child(Separator::horizontal()),
            )
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("tc-modal-cancel")
                            .outline()
                            .small()
                            .label(l10n::tr("action.cancel"))
                            .on_click(move |_, window, cx| {
                                ws_cancel.update(cx, |w, cx| {
                                    w.pending_toolchain_modal = None;
                                    cx.notify();
                                });
                                window.close_dialog(cx);
                            }),
                    )
                    .child(confirm_btn),
            )
    })
}

impl Render for MainSplitView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let section = {
            let ws = self.workspace.read(cx);
            self.detail_views.retain(|(pid, view)| {
                ws.projects
                    .iter()
                    .any(|p| p.entry.id == *pid && p.entry.path == view.read(cx).directory)
            });
            ws.active_section.clone()
        };

        let ws_entity = self.workspace.clone();
        let this_entity = cx.entity();
        let content: AnyElement = match section {
            SidebarSection::Settings => self.settings_view.clone().into_any_element(),
            SidebarSection::Project(pid) => {
                self.project_detail_for(pid, window, cx).into_any_element()
            }
            SidebarSection::Devices => {
                devices::render_devices(self.workspace.read(cx), &ws_entity, cx)
            }
            SidebarSection::Toolchains => {
                toolchains::render_toolchains(self.workspace.read(cx), &ws_entity, cx)
            }
            SidebarSection::ToolLog => self.tool_log_view.clone().into_any_element(),
        };

        let fraction = self
            .sidebar_animation
            .fraction(self.sidebar_visible, window, cx);
        let width = self
            .sidebar_state
            .read(cx)
            .sizes()
            .first()
            .copied()
            .map(f32::from)
            .filter(|w| *w > 0.)
            .unwrap_or(260.)
            .clamp(204., 340.);
        let sidebar_width = width * fraction;
        let ws = self.workspace.read(cx);
        let content = v_flex()
            .id("main-detail")
            .test_support()
            .size_full()
            .child(div().flex_1().overflow_hidden().child(content))
            .child(status_bar::render_status_bar(ws, &ws_entity, cx))
            .into_any_element();
        let root = v_flex()
            .track_focus(&self.focus_handle)
            .size_full()
            .font_family(ui_font_family())
            .text_size(type_scale::BODY)
            .bg(cx.theme().sidebar)
            .text_color(cx.theme().foreground)
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(title_bar::TITLE_BAR_HEIGHT))
                    .flex_shrink_0()
                    .child(
                        div()
                            .id("detail-title-background")
                            .test_support()
                            .absolute()
                            .left(px(sidebar_width))
                            .border_b_1()
                            .when(sidebar_width > 0., Styled::border_l_1)
                            .border_color(cx.theme().title_bar_border)
                            .right_0()
                            .h_full()
                            .bg(if ws.active_section == SidebarSection::Devices {
                                cx.theme().background
                            } else {
                                cx.theme().title_bar
                            }),
                    )
                    .child(title_bar::render_title_bar(
                        ws,
                        window,
                        &ws_entity,
                        sidebar_width,
                        move |_, cx| {
                            this_entity.update(cx, |v, cx| {
                                v.toggle_sidebar(cx);
                            });
                        },
                        cx,
                    )),
            )
            .child(div().flex_1().overflow_hidden().child(
                if self.sidebar_animation.transition.is_some() {
                    gpui_kit::component::h_flex()
                        .size_full()
                        .child(
                            div()
                                .h_full()
                                .w(px(sidebar_width))
                                .flex_shrink_0()
                                .overflow_hidden()
                                .child(
                                    div()
                                        .size_full()
                                        .w(px(width))
                                        .ml(px(sidebar_width - width))
                                        .child(sidebar::render_sidebar(ws, &ws_entity, cx)),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .h_full()
                                .overflow_hidden()
                                .when(sidebar_width > 0., |d| {
                                    d.border_l_1().border_color(cx.theme().sidebar_border)
                                })
                                .child(content),
                        )
                        .into_any_element()
                } else if self.sidebar_visible {
                    h_resizable("main-split-layout")
                        .with_state(&self.sidebar_state)
                        .on_resize(cx.listener(|_, _, _, cx| cx.notify()))
                        .child(
                            resizable_panel()
                                .size(px(width))
                                .size_range(px(204.)..px(340.))
                                .child(sidebar::render_sidebar(ws, &ws_entity, cx)),
                        )
                        .child(resizable_panel().child(content))
                        .into_any_element()
                } else {
                    content
                },
            ));

        Self::bind_actions(root, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::{MainSplitView, PreferencesStore, Uuid, commands, theme};
    use gpui_kit::{
        AppContext, Context, TestAppContext, base::Root, px, size, test::TestWindowExt,
    };
    use tekmor_workbench::layout::ConsolePane;

    #[gpui_kit::test]
    fn add_project_and_switch_panes(cx: &mut TestAppContext) {
        let root = std::env::temp_dir().join(format!("tekmor-ui-{}", Uuid::new_v4()));
        let project = root.join("example");
        std::fs::create_dir_all(&project).unwrap();
        let _cleanup =
            std::mem::DropGuard::new(root.clone(), |dir| std::fs::remove_dir_all(dir).unwrap());
        std::fs::write(project.join("CMakeLists.txt"), "project(example NONE)").unwrap();
        let presets = r#"{"version":3,"configurePresets":[{"name":"Release"}]}"#;
        std::fs::write(project.join("CMakePresets.json"), presets).unwrap();
        let settings = root.join("settings.json");
        let mut store = PreferencesStore::load_or_default(settings.clone()).unwrap();
        store.data_mut().auto_check_updates = false;
        cx.update(|cx| {
            gpui_kit::init(cx);
            commands::register_keybindings(cx);
            theme::apply_theme(theme::AppearanceMode::Dark, 1., None, cx);
        });
        let mut owner = None;
        let handle = cx.open_window(
            size(px(880.), px(560.)),
            |window, cx: &mut Context<'_, Root>| {
                let view = cx.new(|cx| MainSplitView::new(store, window, cx));
                owner = Some(view.read(cx).workspace.clone());
                Root::new(view, window, cx)
            },
        );
        let owner = owner.unwrap();
        for (selection, count) in [
            (None, 0),
            (Some(project.clone()), 1),
            (Some(project.clone()), 1),
        ] {
            cx.update_window(handle.into(), |_, window, cx| {
                window.render_frame(cx);
                window.click("add-project-control", cx);
            })
            .unwrap();
            assert!(cx.did_prompt_for_paths());
            cx.simulate_path_prompt_response(|opts| {
                assert!(opts.directories && !opts.files && !opts.multiple);
                selection.map(|dir| vec![dir])
            });
            cx.run_until_parked();
            cx.update(|cx| assert_eq!(owner.read(cx).store.data().projects.len(), count));
        }
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            let title = window.find("detail-title-background").bounds();
            let detail = window.find("main-detail").bounds();
            assert_eq!(title.left(), detail.left());
            assert_eq!(title.bottom(), detail.top());
            assert_eq!(title.right(), detail.right());
            let p = owner.read(cx).visible_project().unwrap();
            assert_eq!(
                p.prefs.configuration.cmake.configure_preset.as_deref(),
                Some("Release")
            );
            window.click("serial", cx);
            window.render_frame(cx);
            assert_eq!(
                owner.read(cx).store.data().workbench_layout.active_pane,
                ConsolePane::Serial
            );
        })
        .unwrap();
        let saved = PreferencesStore::load_or_default(settings).unwrap();
        assert_eq!(saved.data().projects.len(), 1);
        assert_eq!(
            std::fs::read_to_string(project.join("CMakePresets.json")).unwrap(),
            presets
        );
    }
}
