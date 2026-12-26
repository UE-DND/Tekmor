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
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::dialog::{Cancel, Confirm, DialogFooter, DialogId};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::separator::Separator;
use gpui_kit::component::{
    ActiveTheme, ResizableState, Sizable as _, WindowExt as _, h_flex, h_resizable,
    resizable_panel, v_flex,
};
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, FocusHandle, IntoElement, Render, Subscription, Window,
    div, prelude::*, px,
};
use ochetos_core::l10n;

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
    pub(super) sidebar: sidebar::SidebarState,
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
        let focus_lost = cx.on_focus_lost(window, |this, window, cx| {
            if window.has_active_dialog(cx) || window.has_active_sheet(cx) {
                return;
            }
            let target = window
                .focus_lost_restore_target(cx)
                .unwrap_or_else(|| this.focus_handle.clone());
            target.focus(window, cx);
            window.defer(cx, |window, _| window.refresh());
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
        let sidebar = sidebar::SidebarState::new(cx);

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
            sidebar,
            _subscriptions: vec![sub_ws, sub_app, focus_lost],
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
                    dialog
                        .title(headline.clone())
                        .width(px(460.))
                        .on_ok(move |_, _, cx| confirm_pending_hardware(&ws_ok, false, cx))
                        .on_close(move |_, _, cx| {
                            let _ = weak.update(cx, |v, _| v.hw_dialog_id = None);
                            ws_close.update(cx, Workspace::dismiss_confirmation);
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

fn confirm_toolchain_modal(ws: &Entity<Workspace>, remove: bool, cx: &mut App) -> bool {
    ws.update(cx, |w, cx| {
        let Some(m) = w.pending_toolchain_modal.take_if(|modal| {
            matches!(
                modal,
                PendingToolchainModal::RemoveObsolete { .. }
                    | PendingToolchainModal::UninstallBundle { .. }
            ) == remove
        }) else {
            return false;
        };
        cx.notify();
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
            PendingToolchainModal::UninstallBundle { name, versions } => {
                w.execute_uninstall_bundle(name, versions, cx);
            }
        }
        true
    })
}

fn open_toolchain_modal(
    modal: &PendingToolchainModal,
    ws_entity: &Entity<Workspace>,
    on_closed: impl Fn(&mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> DialogId {
    let sep = l10n::tr("tools.listSeparator");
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
                    .join(&sep)],
            ),
            l10n::tr("tools.action.removeOldVersions"),
            true,
        ),
        PendingToolchainModal::UninstallBundle { name, versions } => (
            l10n::tr_args("tools.uninstall.title", &[name]),
            l10n::tr_args(
                "tools.uninstall.message",
                &[&versions
                    .iter()
                    .map(|b| format!("{}@{}", b.name, b.version))
                    .collect::<Vec<_>>()
                    .join(&sep)],
            ),
            l10n::tr("tools.action.uninstallConfirm"),
            true,
        ),
    };

    let on_closed = std::rc::Rc::new(on_closed);
    let ws_entity = ws_entity.clone();
    if danger {
        let ws_close = ws_entity.clone();
        let ws_ok = ws_entity;
        return crate::ui::open_destructive_alert_dialog(
            crate::ui::DestructiveConfirmSpec {
                title,
                body,
                cancel_id: "tc-modal-cancel",
                confirm_id: "tc-modal-confirm",
                confirm_label,
            },
            move |_, cx| {
                confirm_toolchain_modal(&ws_ok, true, cx);
            },
            move |cx| {
                on_closed(cx);
                ws_close.update(cx, |w, cx| {
                    if w.pending_toolchain_modal.take().is_some() {
                        cx.notify();
                    }
                });
            },
            window,
            cx,
        );
    }

    window.open_dialog(cx, move |dialog, window, cx| {
        let ws_close = ws_entity.clone();
        let ws_ok_action = ws_entity.clone();
        let on_closed = on_closed.clone();

        let confirm_btn =
            crate::ui::dialog_button("tc-modal-confirm", Confirm { secondary: false }, window, cx)
                .primary()
                .small()
                .label(confirm_label.clone());

        dialog
            .title(title.clone())
            .width(px(440.))
            .on_ok(move |_, _, cx| confirm_toolchain_modal(&ws_ok_action, false, cx))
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
                        crate::ui::dialog_button("tc-modal-cancel", Cancel, window, cx)
                            .outline()
                            .small()
                            .label(l10n::tr("action.cancel")),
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
        let content = div().size_full().overflow_hidden().child(content);
        let body: AnyElement = if sidebar_visible || self.sidebar_animation.transition.is_some() {
            let side_el = self.sidebar.render(ws, &ws_entity, window, cx);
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
