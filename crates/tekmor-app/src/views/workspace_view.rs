use super::PanelAnimation;
use crate::preferences::{Page, PreferencesStore};
use crate::theme::type_scale;
use crate::theme::{self, CalloutKind, ui_font_family};
use crate::views::{
    devices,
    hardware_confirmation::{HardwareConfirmationModal, confirm_pending_hardware},
    option_bytes,
    project::ProjectPage,
    settings::SettingsView,
    sidebar, status_bar, title_bar,
    toolchains::ToolchainsView,
};
use crate::workspace::{PendingToolchainModal, Workspace, commands};
use crate::{components::workbench::WorkbenchView, workspace::Target};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::{DialogFooter, DialogId};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::separator::Separator;
use gpui_kit::component::{
    ActiveTheme, ResizableState, Sizable as _, WindowExt as _, h_flex, h_resizable,
    resizable_panel, v_flex,
};
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, FocusHandle, IntoElement, Render, Subscription,
    TestSupportExt, Window, div, prelude::*, px,
};
use tekmor_core::l10n;

use uuid::Uuid;

struct WorkspaceNotice;

pub struct WorkspaceView {
    pub workspace: Entity<Workspace>,
    flash: Entity<WorkbenchView>,
    serial: Entity<WorkbenchView>,
    detail_views: Vec<(Uuid, Entity<ProjectPage>)>,
    toolchains_view: Entity<ToolchainsView>,
    settings_view: Entity<SettingsView>,
    hw_dialog_id: Option<DialogId>,
    ob_dialog_id: Option<DialogId>,
    tc_dialog_id: Option<DialogId>,
    last_notice_seq: u64,
    sidebar_animation: PanelAnimation,
    sidebar_split: Entity<ResizableState>,
    focus_handle: FocusHandle,
    sidebar_focus: FocusHandle,
    sidebar_scroll: gpui_kit::ScrollHandle,
    sidebar_recent: Option<Vec<Uuid>>,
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

impl WorkspaceView {
    pub fn new(store: PreferencesStore, window: &mut Window, cx: &mut Context<'_, Self>) -> Self {
        let workspace = cx.new(|cx| Workspace::initialize(store, cx));
        let toolchains_view = cx.new(|cx| ToolchainsView::new(workspace.clone(), window, cx));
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

        let sidebar_visible = workspace.read(cx).store.data().sidebar_visible;
        let sidebar_split = cx.new(|_| ResizableState::default());
        let sidebar_focus = cx.focus_handle().tab_stop(true);

        Self {
            flash: cx.new(|cx| WorkbenchView::new(Target::Flash, workspace.clone(), window, cx)),
            serial: cx.new(|cx| WorkbenchView::new(Target::Serial, workspace.clone(), window, cx)),
            workspace,
            detail_views: Vec::new(),
            toolchains_view,
            settings_view,
            hw_dialog_id: None,
            ob_dialog_id: None,
            tc_dialog_id: None,
            last_notice_seq: 0,
            sidebar_animation: PanelAnimation::new(sidebar_visible),
            sidebar_split,
            focus_handle,
            sidebar_focus,
            sidebar_scroll: gpui_kit::ScrollHandle::new(),
            sidebar_recent: None,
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
                let initial_focus = std::cell::Cell::new(true);
                window.open_dialog(cx, move |dialog, window, cx| {
                    if initial_focus.replace(false) {
                        modal.update(cx, |modal, cx| modal.focus_address(window, cx));
                    }
                    let ws_close = ws_hw.clone();
                    let ws_ok = ws_hw.clone();
                    let weak = weak_hw.clone();
                    let is_erase = matches!(
                        ws_hw
                            .read(cx)
                            .pending_confirmation
                            .as_ref()
                            .map(|p| &p.action),
                        Some(crate::workspace::PendingSafetyAction::EraseFlash)
                    );
                    dialog
                        .title(headline.clone())
                        .width(px(460.))
                        .when(!is_erase, |d| {
                            d.on_ok(move |_, _, cx| confirm_pending_hardware(&ws_ok, cx))
                        })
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
    ) -> Entity<ProjectPage> {
        if let Some((_, existing)) = self.detail_views.iter().find(|(pid, _)| *pid == id) {
            return existing.clone();
        }
        let ws = self.workspace.clone();
        let created = cx.new(|cx| ProjectPage::new(id, ws, window, cx));
        self.detail_views.push((id, created.clone()));
        created
    }

    fn bind_actions(this: Div, cx: &Context<'_, Self>) -> Div {
        this.on_action(cx.listener(|v, _: &commands::OpenProject, _, cx| {
            Workspace::choose_path(&v.workspace, true, cx, Workspace::add_project);
        }))
        .on_action(cx.listener(|v, _: &commands::StopWorkflow, _, cx| {
            v.workspace.update(cx, Workspace::stop_active_task);
        }))
        .on_action(cx.listener(|v, _: &commands::ToggleSidebar, _, cx| {
            v.workspace.update(cx, Workspace::toggle_sidebar);
        }))
        .on_action(cx.listener(|v, _: &commands::OpenSettings, _, cx| {
            v.workspace.update(cx, |w, cx| {
                w.navigate(Page::Settings, cx);
            });
        }))
        .on_action(cx.listener(|_, _: &commands::MinimizeWindow, window, _| {
            window.minimize_window();
        }))
        .on_action(cx.listener(|_, _: &commands::ZoomWindow, window, _| {
            window.zoom_window();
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

fn confirm_toolchain_modal(ws: &Entity<Workspace>, cx: &mut App) {
    ws.update(cx, |w, cx| {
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
        let ws_ok_action = ws_entity.clone();
        let on_closed = on_closed.clone();

        let confirm_btn = Button::new("tc-modal-confirm")
            .small()
            .label(confirm_label.clone())
            .map(|btn| if danger { btn.danger() } else { btn.primary() })
            .on_click(move |_, window, cx| {
                confirm_toolchain_modal(&ws_ok, cx);
                window.close_dialog(cx);
            });

        dialog
            .title(title.clone())
            .width(px(440.))
            .when(!danger, |d| {
                d.on_ok(move |_, _, cx| {
                    confirm_toolchain_modal(&ws_ok_action, cx);
                    true
                })
            })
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

impl Render for WorkspaceView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let section = {
            let ws = self.workspace.read(cx);
            self.detail_views.retain(|(pid, view)| {
                ws.projects
                    .iter()
                    .any(|p| p.entry.id == *pid && p.entry.path == view.read(cx).directory)
            });
            ws.active_page.clone()
        };

        let ws_entity = self.workspace.clone();
        let mut root = v_flex().track_focus(&self.focus_handle);
        let content: AnyElement = match section {
            Page::Settings => self.settings_view.clone().into_any_element(),
            Page::Project(pid) => {
                root = super::project::bind_actions(root, pid, &ws_entity);
                let project = self.project_detail_for(pid, window, cx);
                root = WorkbenchView::bind_actions(root, &project.read(cx).workbench);
                project.into_any_element()
            }
            Page::Flash => {
                root = super::flash::bind_actions(root, &ws_entity);
                root = WorkbenchView::bind_actions(root, &self.flash);
                super::flash::render(ws_entity.read(cx), &ws_entity, self.flash.clone(), cx)
            }
            Page::Serial => {
                root = super::serial::bind_actions(root, Target::Serial, &ws_entity);
                root = WorkbenchView::bind_actions(root, &self.serial);
                super::serial::render(self.serial.clone(), cx)
            }
            Page::Devices => devices::render_devices(ws_entity.read(cx), &ws_entity, cx),
            Page::Toolchains => {
                root = ToolchainsView::bind_actions(root, &self.toolchains_view, &ws_entity);
                self.toolchains_view.clone().into_any_element()
            }
        };

        let sidebar_visible = self.workspace.read(cx).store.data().sidebar_visible;
        let sidebar_fraction = self.sidebar_animation.fraction(sidebar_visible, window, cx);
        let ws = self.workspace.read(cx);
        let sidebar_width = ws.store.data().sidebar_width;
        let content = div()
            .id("main-detail")
            .test_support()
            .size_full()
            .overflow_hidden()
            .child(content);
        let body: AnyElement = if sidebar_visible || self.sidebar_animation.transition.is_some() {
            // Navigation updates recency immediately. Keep the displayed order until focus leaves.
            let prefs = ws.store.data();
            let recent = if sidebar_visible
                && self.sidebar_focus.is_focused(window)
                && prefs.project_sort == crate::preferences::ProjectSort::Recent
            {
                self.sidebar_recent
                    .get_or_insert_with(|| prefs.recent_projects.clone())
                    .as_slice()
            } else {
                self.sidebar_recent = None;
                &prefs.recent_projects
            };
            let side_el = sidebar::render_sidebar(
                ws,
                &ws_entity,
                &self.sidebar_focus,
                &self.sidebar_scroll,
                recent,
                cx,
            );
            if self.sidebar_animation.transition.is_some() {
                h_flex()
                    .size_full()
                    .child(
                        div()
                            .flex_shrink_0()
                            .w(px(sidebar_width * sidebar_fraction))
                            .h_full()
                            .overflow_hidden()
                            .child(div().w(px(sidebar_width)).h_full().child(side_el)),
                    )
                    .child(div().flex_1().h_full().overflow_hidden().child(content))
                    .into_any_element()
            } else {
                let owner = self.workspace.clone();
                h_resizable("main-split-layout")
                    .on_resize(move |state, _, cx| {
                        if let Some(width) = state.read(cx).sizes().first().copied() {
                            owner.update(cx, |w, _| {
                                w.store.data_mut().sidebar_width =
                                    f32::from(width).clamp(204., 340.);
                                w.save_preferences();
                            });
                        }
                    })
                    .with_state(&self.sidebar_split)
                    .child(
                        resizable_panel()
                            .size(px(sidebar_width))
                            .size_range(px(204.)..px(340.))
                            .child(side_el),
                    )
                    .child(resizable_panel().child(content))
                    .into_any_element()
            }
        } else {
            content.into_any_element()
        };
        let root = root
            .size_full()
            .font_family(ui_font_family())
            .text_size(type_scale::BODY)
            .bg(cx.theme().sidebar)
            .text_color(cx.theme().foreground)
            .child(title_bar::render(sidebar_visible, &ws_entity, cx))
            .child(div().flex_1().overflow_hidden().child(body))
            .child(status_bar::render_status_bar(ws, &ws_entity, cx));

        Self::bind_actions(root, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::{PreferencesStore, Uuid, WorkspaceView, commands, theme};
    use crate::preferences::{Page, ProjectPreferences, StoredProjectEntry};
    use gpui_kit::{
        AppContext, Context, TestAppContext, base::Root, px, size, test::TestWindowExt,
    };
    use tekmor_core::l10n::{self, AppLanguage};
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
        open_workspace_store(cx, store, 880., 560.)
    }

    fn open_workspace_store(
        cx: &mut TestAppContext,
        store: PreferencesStore,
        width: f32,
        height: f32,
    ) -> (
        gpui_kit::WindowHandle<Root>,
        gpui_kit::Entity<super::Workspace>,
    ) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            commands::register_keybindings(cx);
            theme::apply_theme(theme::AppearanceMode::Dark, 1., None, cx);
        });
        let mut owner = None;
        let handle = cx.open_window(
            size(px(width), px(height)),
            |window, cx: &mut Context<'_, Root>| {
                let view = cx.new(|cx| WorkspaceView::new(store, window, cx));
                owner = Some(view.read(cx).workspace.clone());
                Root::new(view, window, cx)
            },
        );
        (handle, owner.unwrap())
    }

    fn open_project_workspace(
        cx: &mut TestAppContext,
        root: &std::path::Path,
        mut prefs: ProjectPreferences,
        width: f32,
        height: f32,
    ) -> (
        Uuid,
        gpui_kit::WindowHandle<Root>,
        gpui_kit::Entity<super::Workspace>,
    ) {
        let project_id = Uuid::new_v4();
        let project_dir = root.join("example");
        std::fs::create_dir_all(&project_dir).unwrap();
        std::fs::write(project_dir.join("CMakeLists.txt"), "project(example NONE)").unwrap();
        std::fs::write(
            project_dir.join("CMakePresets.json"),
            r#"{"version":3,"configurePresets":[{"name":"Release"}]}"#,
        )
        .unwrap();

        let mut store = PreferencesStore::load_or_default(root.join("settings.json")).unwrap();
        store.data_mut().auto_check_updates = false;
        store.data_mut().language = AppLanguage::English;
        store.data_mut().projects.push(StoredProjectEntry {
            id: project_id,
            name: "example".into(),
            path: project_dir,
        });
        if prefs.configuration.cmake.configure_preset.is_none()
            && prefs.configuration.cmake.toolchain_file.is_none()
        {
            prefs.configuration.cmake.configure_preset = Some("Release".into());
        }
        store.set_project_prefs(project_id, &prefs).unwrap();
        store.data_mut().last_page = Some(Page::Project(project_id));
        store.data_mut().recent_projects.push(project_id);

        let (handle, owner) = open_workspace_store(cx, store, width, height);
        (project_id, handle, owner)
    }

    fn click_test_label(window: &mut gpui_kit::Window, label: &str, cx: &mut gpui_kit::App) {
        use gpui_kit::test::{TestEventExt, TestQueryExt};

        let at = window.find_by_label(label).bounds().center();
        window.pointer_down(at, gpui_kit::MouseButton::Left, cx);
        window.pointer_up(at, gpui_kit::MouseButton::Left, cx);
    }

    fn l10n_variants(key: &str) -> [String; 2] {
        [
            l10n::tr_with_lang(key, AppLanguage::English),
            l10n::tr_with_lang(key, AppLanguage::ZhHans),
        ]
    }

    fn has_l10n_label(window: &gpui_kit::Window, key: &str) -> bool {
        use gpui_kit::test::TestQueryExt;

        let labels = l10n_variants(key);
        window.elements().into_iter().any(|element| {
            element
                .label()
                .is_some_and(|label| labels.iter().any(|expected| label == expected))
        })
    }

    fn find_l10n_menu_item(
        window: &gpui_kit::Window,
        key: &str,
    ) -> Option<gpui_kit::test::ElementSnapshot> {
        use gpui_kit::test::TestQueryExt;

        let labels = l10n_variants(key);
        window.elements().into_iter().find(|element| {
            element.role() == Some(gpui_kit::Role::MenuItem)
                && element
                    .label()
                    .is_some_and(|label| labels.iter().any(|expected| label == expected))
        })
    }

    fn click_l10n_menu_item(window: &mut gpui_kit::Window, key: &str, cx: &mut gpui_kit::App) {
        use gpui_kit::test::TestEventExt;

        let item = find_l10n_menu_item(window, key)
            .unwrap_or_else(|| panic!("missing menu item for {key}"));
        let at = item.bounds().center();
        window.pointer_down(at, gpui_kit::MouseButton::Left, cx);
        window.pointer_up(at, gpui_kit::MouseButton::Left, cx);
    }

    fn config_button_label_matches(
        window: &gpui_kit::Window,
        id: &'static str,
        role_key: &str,
        value: &str,
    ) -> bool {
        let button = window.find(id);
        l10n_variants(role_key).iter().any(|role| {
            let expected = format!("{role}: {value}");
            button.label() == Some(expected.as_str())
        })
    }

    fn config_button_label_matches_l10n(
        window: &gpui_kit::Window,
        id: &'static str,
        role_key: &str,
        value_key: &str,
    ) -> bool {
        let button = window.find(id);
        l10n_variants(role_key).iter().any(|role| {
            l10n_variants(value_key).iter().any(|value| {
                let expected = format!("{role}: {value}");
                button.label() == Some(expected.as_str())
            })
        })
    }

    #[gpui_kit::test]
    fn project_preset_and_target_roles_remain_visible(cx: &mut TestAppContext) {
        let root = std::env::temp_dir().join(format!("tekmor-role-labels-{}", Uuid::new_v4()));
        let _cleanup =
            std::mem::DropGuard::new(root.clone(), |dir| std::fs::remove_dir_all(dir).unwrap());

        let _restore = std::mem::DropGuard::new(l10n::language(), l10n::set_language);
        let (_, handle, owner) =
            open_project_workspace(cx, &root, ProjectPreferences::default(), 1120., 720.);

        for (width, height) in [(1120., 720.), (880., 560.)] {
            cx.simulate_window_resize(handle.into(), size(px(width), px(height)));
            cx.update_window(handle.into(), |_, window, cx| {
                window.render_frame(cx);
                let toolbar = window.find("page-toolbar").bounds();
                let preset = window.find("qb-preset-btn");
                assert!(config_button_label_matches(
                    window,
                    "qb-preset-btn",
                    "quickbar.preset.label",
                    "Release"
                ));
                assert!(preset.visible());
                assert!(preset.bounds().left() >= toolbar.left());
                assert!(preset.bounds().right() <= toolbar.right());

                let target = window.find("qb-target-btn");
                assert!(config_button_label_matches_l10n(
                    window,
                    "qb-target-btn",
                    "quickbar.target.label",
                    "quickbar.target.select"
                ));
                assert!(target.visible());
                assert!(target.bounds().left() >= toolbar.left());
                assert!(target.bounds().right() <= toolbar.right());

                let method = match owner.read(cx).projects[0].state.prefs.configuration.flash {
                    tekmor_core::project::FlashMethod::Swd => "SWD",
                    tekmor_core::project::FlashMethod::Dfu => "DFU",
                    tekmor_core::project::FlashMethod::Uart => "UART",
                };
                assert!(config_button_label_matches(
                    window,
                    "qb-method-btn",
                    "quickbar.flash.label",
                    method
                ));
                let method = window.find("qb-method-btn");
                assert!(method.visible());
                assert!(method.bounds().left() >= toolbar.left());
                assert!(method.bounds().right() <= toolbar.right());

                let build_and_flash = window.find("project-build-flash");
                assert!(build_and_flash.visible());
                assert!(
                    l10n_variants("action.buildAndFlash")
                        .iter()
                        .any(|label| build_and_flash.label() == Some(label.as_str()))
                );
                assert!(build_and_flash.bounds().right() <= toolbar.right());
            })
            .unwrap();
        }
    }

    #[gpui_kit::test]
    fn preset_and_target_menus_follow_configuration_modes(cx: &mut TestAppContext) {
        use gpui_kit::test::TestQueryExt;

        let root = std::env::temp_dir().join(format!("tekmor-config-menus-{}", Uuid::new_v4()));
        let _cleanup =
            std::mem::DropGuard::new(root.clone(), |dir| std::fs::remove_dir_all(dir).unwrap());
        let _restore = std::mem::DropGuard::new(l10n::language(), l10n::set_language);
        let (project_id, handle, owner) =
            open_project_workspace(cx, &root, ProjectPreferences::default(), 1120., 720.);

        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("qb-preset-btn", cx);
            window.render_frame(cx);
            assert!(has_l10n_label(window, "quickbar.preset.picker"));
            assert!(find_l10n_menu_item(window, "quickbar.preset.useToolchain").is_some());
            assert!(window.try_find_by_label("Release").is_some());
            click_l10n_menu_item(window, "quickbar.preset.useToolchain", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update(|cx| {
            let ws = owner.read(cx);
            let cmake = &ws.projects[0].state.prefs.configuration.cmake;
            assert_eq!(cmake.configure_preset, None);
            assert_eq!(cmake.toolchain_file, None);
        });
        cx.update(|cx| {
            owner.update(cx, |w, cx| {
                let cmake = &mut w.projects[0].state.prefs.configuration.cmake;
                cmake.toolchain_file = Some("cmake/arm-none-eabi.cmake".into());
                cmake.build_type = tekmor_core::project::CMakeBuildType::Release;
                cx.notify();
            });
        });

        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(config_button_label_matches(
                window,
                "qb-preset-btn",
                "quickbar.preset.label",
                "arm-none-eabi.cmake · Release"
            ));
            owner.update(cx, |w, cx| {
                w.projects[0].state.prefs.configuration.cmake.build_type =
                    tekmor_core::project::CMakeBuildType::Debug;
                cx.notify();
            });
            window.render_frame(cx);
            assert!(config_button_label_matches(
                window,
                "qb-preset-btn",
                "quickbar.preset.label",
                "arm-none-eabi.cmake"
            ));
            window.click("qb-preset-btn", cx);
            window.render_frame(cx);
            assert!(find_l10n_menu_item(window, "inspector.buildType").is_some());
            assert!(find_l10n_menu_item(window, "quickbar.preset.toolchainSettings").is_some());
        })
        .unwrap();
        cx.simulate_keystrokes(handle.into(), "escape");
        cx.run_until_parked();

        cx.update(|cx| {
            owner.update(cx, |w, cx| {
                let project = w
                    .projects
                    .iter_mut()
                    .find(|project| project.entry.id == project_id)
                    .unwrap();
                project.targets = vec!["app".into(), "bootloader".into()];
                cx.notify();
            });
        });
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("qb-target-btn", cx);
            window.render_frame(cx);
            assert!(has_l10n_label(window, "quickbar.target.picker"));
            assert!(has_l10n_label(window, "quickbar.target.unselected"));
            assert!(find_l10n_menu_item(window, "quickbar.target.reload").is_some());
            click_test_label(window, "app", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update(|cx| {
            let ws = owner.read(cx);
            assert_eq!(
                ws.projects[0]
                    .state
                    .prefs
                    .configuration
                    .cmake
                    .target
                    .as_deref(),
                Some("app")
            );
            owner.update(cx, |w, cx| {
                let project = w
                    .projects
                    .iter_mut()
                    .find(|project| project.entry.id == project_id)
                    .unwrap();
                project.targets.clear();
                project.state.prefs.configuration.cmake.target = None;
                cx.notify();
            });
        });
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("qb-target-btn", cx);
            window.render_frame(cx);
            assert!(has_l10n_label(window, "quickbar.target.notLoaded"));
            assert!(find_l10n_menu_item(window, "quickbar.target.reload").is_some());
        })
        .unwrap();
        cx.simulate_keystrokes(handle.into(), "escape");
        cx.run_until_parked();

        cx.update(|cx| {
            owner.update(cx, |w, cx| {
                w.tool_status = Some(tekmor_core::cube_bundles::CubeToolStatus {
                    build_bundles: Vec::new(),
                    programmer_bundles: Vec::new(),
                    previous_bundles: Vec::new(),
                    obsolete_bundles: Vec::new(),
                    build_issue: Some("missing gnu-tools-for-stm32".into()),
                    programmer_issue: None,
                });
                cx.notify();
            });
        });
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            window.click("qb-target-btn", cx);
            window.render_frame(cx);
            click_l10n_menu_item(window, "action.openTools", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update(|cx| assert_eq!(owner.read(cx).active_page, Page::Toolchains));
    }

    #[gpui_kit::test]
    fn notifications_anchor_bottom_right_above_status_bar(cx: &mut TestAppContext) {
        use gpui_kit::component::{WindowExt as _, notification::Notification};
        use gpui_kit::test::{TestEventExt as _, TestQueryExt};
        use gpui_kit::{Role, px};
        use std::time::Duration;

        let root = std::env::temp_dir().join(format!("tekmor-notifications-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let _cleanup =
            std::mem::DropGuard::new(root.clone(), |dir| std::fs::remove_dir_all(dir).unwrap());
        let (handle, _) = open_workspace(cx, root.join("settings.json"));

        for message in ["first notification", "second notification"] {
            cx.update_window(handle.into(), |_, window, cx| {
                window.push_notification(Notification::info(message).autohide(false), cx);
                window.render_frame(cx);
            })
            .unwrap();
            cx.background_executor
                .advance_clock(Duration::from_millis(500));
            cx.run_until_parked();
        }
        cx.background_executor.advance_clock(Duration::from_secs(1));
        cx.run_until_parked();

        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            let alerts = window.find_all_by_role(Role::Alert);
            assert_eq!(alerts.len(), 2);
            let viewport = window.viewport_size();
            let lower = alerts[1].bounds();
            assert_eq!(lower.right(), viewport.width - px(16.));
            assert_eq!(lower.bottom(), viewport.height - px(46.));
            for alert in &alerts {
                let bounds = alert.bounds();
                assert!(bounds.right() <= viewport.width - px(16.));
                assert!(bounds.bottom() <= viewport.height - px(46.));
            }
            window.pointer_move(lower.center(), None, cx);
        })
        .unwrap();

        for _ in 0..8 {
            cx.background_executor
                .advance_clock(Duration::from_millis(100));
            cx.run_until_parked();
            cx.update_window(handle.into(), |_, window, cx| {
                window.render_frame(cx);
            })
            .unwrap();
        }

        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            let alerts = window.find_all_by_role(Role::Alert);
            assert_eq!(alerts.len(), 2);
            let viewport = window.viewport_size();
            let upper = alerts[0].bounds();
            let lower = alerts[1].bounds();
            assert!(
                upper.bottom() <= lower.top(),
                "upper={upper:?} lower={lower:?} alerts={alerts:?}"
            );
            for bounds in [upper, lower] {
                assert!(bounds.right() <= viewport.width - px(16.));
                assert!(bounds.bottom() <= viewport.height - px(46.));
            }
            assert_eq!(lower.right(), viewport.width - px(16.));
            assert_eq!(lower.bottom(), viewport.height - px(46.));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn clear_shortcut_only_affects_the_visible_console(cx: &mut TestAppContext) {
        use crate::preferences::Page;
        use tekmor_workbench::console_buffer::LineKind;
        let root = std::env::temp_dir().join(format!("tekmor-commands-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let _cleanup =
            std::mem::DropGuard::new(root.clone(), |dir| std::fs::remove_dir_all(dir).unwrap());
        let (handle, owner) = open_workspace(cx, root.join("settings.json"));
        #[cfg(target_os = "windows")]
        let clear = "ctrl-k";
        #[cfg(target_os = "macos")]
        let clear = "cmd-k";
        for page in [Page::Settings, Page::Flash, Page::Serial, Page::Toolchains] {
            cx.update_window(handle.into(), |_, window, cx| {
                owner.update(cx, |w, cx| {
                    w.flash.output.append_direct("flash marker", LineKind::Info);
                    w.serial
                        .monitor
                        .output
                        .append_direct("serial marker", LineKind::Info);
                    w.tool_log.append_direct("tools marker", LineKind::Info);
                    w.navigate(page.clone(), cx);
                });
                window.render_frame(cx);
            })
            .unwrap();
            cx.simulate_keystrokes(handle.into(), clear);
            cx.run_until_parked();
            cx.update(|cx| {
                let w = owner.read(cx);
                assert_eq!(
                    w.flash.output.buffer.transcript().contains("flash marker"),
                    page != Page::Flash
                );
                assert_eq!(
                    w.serial
                        .monitor
                        .output
                        .buffer
                        .transcript()
                        .contains("serial marker"),
                    page != Page::Serial
                );
                assert_eq!(
                    w.tool_log.buffer.transcript().contains("tools marker"),
                    page != Page::Toolchains
                );
            });
        }
    }

    #[gpui_kit::test]
    fn window_controls_span_both_columns_across_navigation(cx: &mut TestAppContext) {
        use crate::preferences::Page;
        let root = std::env::temp_dir().join(format!("tekmor-window-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let _cleanup =
            std::mem::DropGuard::new(root.clone(), |dir| std::fs::remove_dir_all(dir).unwrap());
        let (handle, owner) = open_workspace(cx, root.join("settings.json"));
        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            let original = window.find("window-controls-bar").bounds();
            for page in [
                Page::Flash,
                Page::Settings,
                Page::Serial,
                Page::Devices,
                Page::Toolchains,
            ] {
                owner.update(cx, |w, cx| w.navigate(page, cx));
                window.render_frame(cx);
                let bar = window.find("window-controls-bar").bounds();
                let body = window.find("main-detail").bounds();
                let add = window.find("add-project-control").bounds();
                assert_eq!(bar, original);
                assert_eq!(body.top(), bar.bottom());
                assert_eq!(body.right(), bar.right());
                assert!(bar.left() < add.left());
                assert!(add.top() >= body.top());
            }
        })
        .unwrap();
    }

    #[cfg(target_os = "macos")]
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
            let at = window.find("window-controls-bar").bounds().center();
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
            use crate::preferences::Page;
            use tekmor_core::l10n::{self, AppLanguage};
            let _restore = std::mem::DropGuard::new(l10n::language(), l10n::set_language);
            for appearance in [theme::AppearanceMode::Dark, theme::AppearanceMode::Light] {
                theme::apply_theme(appearance, 1., Some(window), cx);
                for language in [AppLanguage::English, AppLanguage::ZhHans] {
                    l10n::set_language(language);
                    for section in [
                        Page::Devices,
                        Page::Flash,
                        Page::Toolchains,
                        Page::Serial,
                        Page::Settings,
                    ] {
                        owner.update(cx, |w, cx| w.navigate(section, cx));
                        window.render_frame(cx);
                        let name = window.find("detail-title").bounds();
                        let title = window.find("page-toolbar").bounds();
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
            let title = window.find("page-toolbar").bounds();
            let add = window.find("add-project-control").bounds();
            let detail = window.find("main-detail").bounds();
            assert_eq!(title.left(), detail.left());
            assert_eq!(title.top(), detail.top());
            assert_eq!(title.right(), detail.right());
            assert!(window.try_find("detail-title").is_none());
            let preset = window.find("qb-preset-btn").bounds();
            assert!(preset.left() >= detail.left() && preset.right() <= detail.right());
            assert!(add.right() <= title.left());
            assert!(add.top() >= window.find("window-controls-bar").bounds().bottom());
            let p = owner.read(cx).visible_project().unwrap();
            assert_eq!(
                p.state
                    .prefs
                    .configuration
                    .cmake
                    .configure_preset
                    .as_deref(),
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
            use crate::preferences::Page;
            use crate::workspace::output::ConsoleKind;
            let (project_id, layout) = owner.update(cx, |w, cx| {
                let id = w.visible_project().unwrap().entry.id;
                w.toggle_workbench_split(cx);
                w.show_pane(ConsolePane::BuildLog, cx);
                let layout = w.store.data().workbench_layout.clone();
                w.navigate(Page::Serial, cx);
                (id, layout)
            });
            window.render_frame(cx);
            owner.update(cx, |w, cx| {
                assert_eq!(w.active_pane(), ConsolePane::Serial);
                w.toggle_workbench_split(cx);
                w.active_tab_mut().unwrap().find_open = true;
                assert!(
                    w.console_tab(ConsoleKind::Serial, Some(crate::workspace::Target::Serial))
                        .unwrap()
                        .find_open
                );
                assert!(
                    !w.console_tab(ConsoleKind::Serial, Some(project_id.into()))
                        .unwrap()
                        .find_open
                );
                w.navigate(Page::Devices, cx);
                w.navigate(Page::Flash, cx);
            });
            window.render_frame(cx);
            assert_eq!(owner.read(cx).active_pane(), ConsolePane::BuildLog);
            owner.update(cx, |w, cx| {
                assert!(!w.active_tab_mut().unwrap().find_open);
                w.navigate(Page::Toolchains, cx);
            });
            window.render_frame(cx);
            owner.update(cx, |w, cx| {
                w.navigate(Page::Project(project_id), cx);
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

    #[gpui_kit::test]
    fn console_find_bar_supports_options_history_navigation_and_focus_restoration(
        cx: &mut TestAppContext,
    ) {
        use crate::preferences::Page;
        use tekmor_workbench::console_buffer::LineKind;

        let root = std::env::temp_dir().join(format!("tekmor-find-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let _cleanup =
            std::mem::DropGuard::new(root.clone(), |dir| std::fs::remove_dir_all(dir).unwrap());
        let (handle, owner) = open_workspace(cx, root.join("settings.json"));

        #[cfg(target_os = "windows")]
        let (find_key, next_key, prev_key) = ("ctrl-f", "ctrl-g", "ctrl-shift-g");
        #[cfg(target_os = "macos")]
        let (find_key, next_key, prev_key) = ("cmd-f", "cmd-g", "cmd-shift-g");

        cx.update_window(handle.into(), |_, window, cx| {
            owner.update(cx, |w, cx| {
                w.flash
                    .output
                    .append_direct("err one\nerror two\nERR three", LineKind::Info);
                w.navigate(Page::Flash, cx);
            });
            window.render_frame(cx);
        })
        .unwrap();

        cx.simulate_keystrokes(handle.into(), find_key);
        cx.run_until_parked();

        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(owner.read(cx).flash.output.find_open);
            assert_eq!(window.find("find-input").focused(), Some(true));
            window.input("err", cx);
        })
        .unwrap();
        cx.run_until_parked();

        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            let out = &owner.read(cx).flash.output;
            assert_eq!(out.search_results.matches.len(), 3);
            assert_eq!(out.search_results.index_of(out.selected_match.as_ref()), 1);

            window.click("find-case-btn", cx);
            window.render_frame(cx);
            assert_eq!(owner.read(cx).flash.output.search_results.matches.len(), 2);

            click_test_label(window, &l10n::tr("search.wholeWord"), cx);
            window.render_frame(cx);
            assert_eq!(owner.read(cx).flash.output.search_results.matches.len(), 1);

            window.click("find-case-btn", cx);
            window.click("find-word-btn", cx);
            window.render_frame(cx);
            assert_eq!(owner.read(cx).flash.output.search_results.matches.len(), 3);

            window.press("enter", cx);
        })
        .unwrap();
        cx.run_until_parked();

        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            let out = &owner.read(cx).flash.output;
            assert_eq!(out.search_results.index_of(out.selected_match.as_ref()), 2);

            window.press("shift-enter", cx);
        })
        .unwrap();
        cx.run_until_parked();

        cx.update(|cx| {
            let out = &owner.read(cx).flash.output;
            assert_eq!(out.search_results.index_of(out.selected_match.as_ref()), 1);
        });

        cx.simulate_keystrokes(handle.into(), next_key);
        cx.run_until_parked();
        cx.update(|cx| {
            let out = &owner.read(cx).flash.output;
            assert_eq!(out.search_results.index_of(out.selected_match.as_ref()), 2);
        });

        cx.simulate_keystrokes(handle.into(), prev_key);
        cx.run_until_parked();
        cx.update(|cx| {
            let out = &owner.read(cx).flash.output;
            assert_eq!(out.search_results.index_of(out.selected_match.as_ref()), 1);
        });

        // Re-invoking Ctrl+F selects existing text so typing overwrites it.
        cx.simulate_keystrokes(handle.into(), find_key);
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.input("two", cx);
        })
        .unwrap();
        cx.run_until_parked();

        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            let out = &owner.read(cx).flash.output;
            assert_eq!(out.search_query, "two");
            assert_eq!(out.search_results.matches.len(), 1);

            // Up recalls previous submitted query; Down restores draft.
            window.press("up", cx);
        })
        .unwrap();
        cx.run_until_parked();

        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(owner.read(cx).flash.output.search_query, "err");

            window.press("down", cx);
        })
        .unwrap();
        cx.run_until_parked();

        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert_eq!(owner.read(cx).flash.output.search_query, "two");

            // Invalid regex surfaces error without panicking.
            window.click("find-regex-btn", cx);
            window.press("secondary-a", cx);
            window.input("[bad", cx);
        })
        .unwrap();
        cx.run_until_parked();

        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            let out = &owner.read(cx).flash.output;
            assert!(out.search_error.is_some());
            assert_eq!(out.search_results.matches, []);

            // Escape closes find bar and restores focus out of find input.
            window.press("escape", cx);
        })
        .unwrap();
        cx.run_until_parked();

        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(!owner.read(cx).flash.output.find_open);
            assert!(window.try_find("find-input").is_none());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn flash_page_shows_drop_overlay_on_file_drag_and_clears_selected_firmware(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::InputEvent as _;

        let root = std::env::temp_dir().join(format!("tekmor-flash-drop-{}", Uuid::new_v4()));
        let _cleanup =
            std::mem::DropGuard::new(root.clone(), |dir| std::fs::remove_dir_all(dir).unwrap());
        let _restore = std::mem::DropGuard::new(l10n::language(), l10n::set_language);

        let (handle, owner) = open_workspace(cx, root.join("settings.json"));
        let firmware = root.join("firmware.bin");
        let paths = gpui_kit::ExternalPaths(std::iter::once(firmware.clone()).collect());

        cx.update(|cx| {
            owner.update(cx, |w, cx| w.navigate(Page::Flash, cx));
        });

        cx.update_window(handle.into(), |_, window, cx| {
            window.render_frame(cx);
            assert!(!window.find("flash-drop-overlay").visible());
            assert!(window.try_find("clear-file").is_none());

            let center = window.find("flash-page").bounds().center();
            window.dispatch_event(
                gpui_kit::FileDropEvent::Entered {
                    position: center,
                    paths: paths.clone(),
                }
                .to_platform_input(),
                cx,
            );
            window.render_frame(cx);
            assert!(window.find("flash-drop-overlay").visible());

            window.dispatch_event(gpui_kit::FileDropEvent::Exited.to_platform_input(), cx);
            window.render_frame(cx);
            assert!(!window.find("flash-drop-overlay").visible());

            window.dispatch_event(
                gpui_kit::FileDropEvent::Entered {
                    position: center,
                    paths,
                }
                .to_platform_input(),
                cx,
            );
            window.render_frame(cx);
            assert!(window.find("flash-drop-overlay").visible());

            window.dispatch_event(
                gpui_kit::FileDropEvent::Submit { position: center }.to_platform_input(),
                cx,
            );
            window.render_frame(cx);
            assert!(!window.find("flash-drop-overlay").visible());
            assert_eq!(owner.read(cx).flash.file.as_ref(), Some(&firmware));
            assert!(window.find("clear-file").visible());

            window.click("clear-file", cx);
            window.render_frame(cx);
            assert_eq!(owner.read(cx).flash.file, None);
            assert!(window.try_find("clear-file").is_none());
        })
        .unwrap();
    }
}
