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
    ActiveTheme, Sizable as _, WindowExt as _, h_resizable, resizable_panel, v_flex,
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
    pub fn new(store: PreferencesStore, window: &mut Window, cx: &mut Context<'_, Self>) -> Self {
        let workspace = cx.new(|cx| Workspace::initialize(store, cx));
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
                .filter(|id| !id.is_nil() || (!skip_nil && w.device_flash))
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
                if let Some(p) = w.visible_project().filter(|_| !w.device_flash) {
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
        .on_action(cx.listener(|v, _: &commands::CloseWindow, window, cx| {
            if v.workspace.update(cx, Workspace::prepare_for_quit) {
                window.remove_window();
            }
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
        let content: AnyElement = match section {
            SidebarSection::Settings => self.settings_view.clone().into_any_element(),
            SidebarSection::Project(pid) => {
                self.project_detail_for(pid, window, cx).into_any_element()
            }
            SidebarSection::Devices if self.workspace.read(cx).device_flash => self
                .project_detail_for(Uuid::nil(), window, cx)
                .into_any_element(),
            SidebarSection::Devices => {
                let owner = ws_entity.clone();
                div()
                    .id("devices-root")
                    .size_full()
                    .on_drop::<gpui_kit::ExternalPaths>(move |paths, _, cx| {
                        super::project_detail::drop_firmware(&owner, Uuid::nil(), paths, cx);
                    })
                    .child(devices::render_devices(
                        self.workspace.read(cx),
                        &ws_entity,
                        cx,
                    ))
                    .into_any_element()
            }
            SidebarSection::Toolchains => {
                toolchains::render_toolchains(self.workspace.read(cx), &ws_entity, cx)
            }
            SidebarSection::ToolLog => self.tool_log_view.clone().into_any_element(),
        };

        let ws = self.workspace.read(cx);
        let content = v_flex()
            .size_full()
            .child(title_bar::render_title_bar(ws, &ws_entity, cx))
            .child(
                div()
                    .id("main-detail")
                    .test_support()
                    .flex_1()
                    .overflow_hidden()
                    .child(content),
            )
            .child(status_bar::render_status_bar(ws, &ws_entity, cx));
        let root = v_flex()
            .track_focus(&self.focus_handle)
            .size_full()
            .font_family(ui_font_family())
            .text_size(type_scale::BODY)
            .bg(cx.theme().sidebar)
            .text_color(cx.theme().foreground)
            .when(cfg!(target_os = "windows"), |root| {
                root.child(title_bar::render_window_controls(window, cx))
            })
            .child(
                div().flex_1().overflow_hidden().child(
                    h_resizable("main-split-layout")
                        .child(
                            resizable_panel()
                                .size(px(260.))
                                .size_range(px(204.)..px(340.))
                                .child(sidebar::render_sidebar(ws, &ws_entity, window, cx)),
                        )
                        .child(resizable_panel().child(content)),
                ),
            );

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

    fn open_workspace(
        cx: &mut TestAppContext,
        settings: std::path::PathBuf,
    ) -> (
        gpui_kit::WindowHandle<Root>,
        gpui_kit::Entity<super::Workspace>,
    ) {
        let mut store = PreferencesStore::load_or_default(settings).unwrap();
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
        (handle, owner.unwrap())
    }

    // GPUI's headless platform stops at start_window_move with unimplemented!().
    #[gpui_kit::test]
    #[should_panic(expected = "not implemented")]
    fn title_drag_survives_workspace_redraw(cx: &mut TestAppContext) {
        use gpui_kit::{MouseButton, point, test::TestEventExt};
        let root = std::env::temp_dir().join(format!("tekmor-drag-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let _cleanup =
            std::mem::DropGuard::new(root.clone(), |dir| std::fs::remove_dir_all(dir).unwrap());
        let (handle, owner) = open_workspace(cx, root.join("settings.json"));
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            let at = window.find("detail-title").bounds().center();
            window.pointer_down(at, MouseButton::Left, cx);
            owner.update(cx, |_, cx| cx.notify());
            window.render_frame(cx);
            window.pointer_move(point(at.x + px(4.), at.y), Some(MouseButton::Left), cx);
        })
        .unwrap();
    }

    #[cfg(target_os = "macos")]
    #[gpui_kit::test]
    fn command_w_respects_window_close_protection(cx: &mut TestAppContext) {
        use tekmor_core::updater::UpdateStatus;
        let root = std::env::temp_dir().join(format!("tekmor-close-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let _cleanup =
            std::mem::DropGuard::new(root.clone(), |dir| std::fs::remove_dir_all(dir).unwrap());
        let (handle, owner) = open_workspace(cx, root.join("settings.json"));
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
        })
        .unwrap();
        cx.update(|cx| owner.update(cx, |w, _| w.updater.status = UpdateStatus::Installing));
        cx.simulate_keystrokes(handle.into(), "cmd-w");
        cx.run_until_parked();
        cx.update(|cx| {
            assert_eq!(cx.windows().len(), 1);
            owner.update(cx, |w, _| w.updater.status = UpdateStatus::Idle);
        });
        cx.simulate_keystrokes(handle.into(), "cmd-w");
        cx.run_until_parked();
        cx.update(|cx| assert_eq!(cx.windows().len(), 0));
    }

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
        let (handle, owner) = open_workspace(cx, settings.clone());
        cx.update_window(handle.into(), |_, window, cx| {
            use crate::preferences::SidebarSection;
            use tekmor_core::l10n::{self, AppLanguage};
            let _restore = std::mem::DropGuard::new(l10n::language(), l10n::set_language);
            for appearance in [theme::AppearanceMode::Dark, theme::AppearanceMode::Light] {
                theme::apply_theme(appearance, 1., Some(window), cx);
                for language in [AppLanguage::English, AppLanguage::ZhHans] {
                    l10n::set_language(language);
                    for section in [
                        SidebarSection::Devices,
                        SidebarSection::Toolchains,
                        SidebarSection::Project(Uuid::nil()),
                    ] {
                        owner.update(cx, |w, cx| w.select_section(section, cx));
                        window.render_frame(cx);
                        let name = window.find("detail-title").bounds();
                        let title = window.find("tekmor-title-bar").bounds();
                        assert!(name.size.width > px(120.) && name.right() <= title.right());
                        assert_eq!(name.left(), title.left() + px(18.));
                    }
                }
            }
        })
        .unwrap();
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
            let title = window.find("tekmor-title-bar").bounds();
            let name = window.find("detail-title").bounds();
            let add = window.find("add-project-control").bounds();
            let detail = window.find("main-detail").bounds();
            assert_eq!(title.left(), detail.left());
            assert_eq!(title.bottom(), detail.top());
            assert_eq!(title.right(), detail.right());
            assert!(
                name.left() > detail.left() && name.right() <= detail.right(),
                "{name:?} {detail:?}"
            );
            assert!(add.right() <= title.left());
            if cfg!(target_os = "macos") && !window.is_fullscreen() {
                assert!(add.top() >= title.bottom());
            } else {
                assert!(add.top() >= title.top() && add.bottom() <= title.bottom());
            }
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
        cx.update_window(handle.into(), |_, window, cx| {
            use crate::preferences::SidebarSection;
            use crate::workspace::output::ConsoleKind;
            let (project_id, layout) = owner.update(cx, |w, cx| {
                let id = w.visible_project().unwrap().entry.id;
                w.toggle_workbench_split(cx);
                w.show_pane(ConsolePane::BuildLog, cx);
                let layout = w.store.data().workbench_layout.clone();
                w.select_section(SidebarSection::Project(Uuid::nil()), cx);
                (id, layout)
            });
            window.render_frame(cx);
            owner.update(cx, |w, cx| {
                assert_eq!(w.active_pane(), ConsolePane::Serial);
                w.toggle_workbench_split(cx);
                w.active_tab_mut().unwrap().find_open = true;
                assert!(
                    w.console_tab(ConsoleKind::Serial, Some(Uuid::nil()))
                        .unwrap()
                        .find_open
                );
                assert!(
                    !w.console_tab(ConsoleKind::Serial, Some(project_id))
                        .unwrap()
                        .find_open
                );
                w.select_section(SidebarSection::Devices, cx);
                w.open_flash_target(Uuid::nil(), cx);
            });
            window.render_frame(cx);
            assert_eq!(owner.read(cx).active_pane(), ConsolePane::BuildLog);
            owner.update(cx, |w, cx| {
                assert!(!w.active_tab_mut().unwrap().find_open);
                w.select_section(SidebarSection::Toolchains, cx);
            });
            window.render_frame(cx);
            owner.update(cx, |w, cx| {
                w.select_section(SidebarSection::Project(project_id), cx);
            });
            window.render_frame(cx);
            assert_eq!(owner.read(cx).store.data().workbench_layout, layout);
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
