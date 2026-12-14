use super::PanelAnimation;
use crate::components::quick_config_bar;
use crate::components::workbench::WorkbenchView;
use crate::views::project_inspector;
use crate::workspace::{PendingSafetyAction, Workspace};
use gpui_kit::component::{
    ActiveTheme, ResizableState, h_flex, h_resizable, resizable_panel, v_flex,
};
use gpui_kit::{
    AnyElement, Context, Entity, ExternalPaths, IntoElement, Render, Window, div, prelude::*, px,
};
use uuid::Uuid;

pub struct ProjectDetailView {
    project_id: Uuid,
    pub directory: std::path::PathBuf,
    ws: Entity<Workspace>,
    pub workbench: Entity<WorkbenchView>,
    animation: PanelAnimation,
    inspector_split: Entity<ResizableState>,
}

impl ProjectDetailView {
    pub fn new(
        project_id: Uuid,
        ws: Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let workbench = cx.new(|cx| WorkbenchView::new(project_id, ws.clone(), window, cx));
        let inspector_split = cx.new(|_| ResizableState::default());
        #[expect(
            clippy::expect_used,
            reason = "ProjectDetailView is only constructed for an open project"
        )]
        let directory = ws
            .read(cx)
            .projects
            .iter()
            .find(|p| p.entry.id == project_id)
            .expect("open project")
            .entry
            .path
            .clone();
        Self {
            animation: PanelAnimation::new(ws.read(cx).store.data().inspector_visible),
            project_id,
            directory,
            ws,
            workbench,
            inspector_split,
        }
    }
}

impl Render for ProjectDetailView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        if self.project_id.is_nil() && !self.ws.read(cx).device_flash {
            return v_flex()
                .size_full()
                .child(self.workbench.clone())
                .into_any_element();
        }
        let inspector_visible =
            self.project_id.is_nil() || self.ws.read(cx).store.data().inspector_visible;
        let fraction = self.animation.fraction(inspector_visible, window, cx);
        let ws = self.ws.read(cx);
        let pid = self.project_id;
        let inspector_width = ws.store.data().inspector_width;

        let quick_bar = quick_config_bar::render_quick_config_bar(ws, pid, &self.ws, cx);
        let inspector_el = (inspector_visible || self.animation.transition.is_some())
            .then(|| project_inspector::render_project_inspector(ws, pid, self.ws.clone(), cx));

        let main_area: AnyElement = if let Some(insp) = inspector_el {
            if self.animation.transition.is_some() {
                h_flex()
                    .size_full()
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .overflow_hidden()
                            .child(self.workbench.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .w(px(inspector_width * fraction))
                            .h_full()
                            .overflow_hidden()
                            .child(div().w(px(inspector_width)).h_full().child(insp)),
                    )
                    .into_any_element()
            } else {
                let owner = self.ws.clone();
                h_resizable(("detail-insp-split", pid.as_u128() as u64))
                    .on_resize(move |state, _, cx| {
                        if let Some(width) = state.read(cx).sizes().get(1).copied() {
                            owner.update(cx, |w, _| {
                                w.store.data_mut().inspector_width =
                                    f32::from(width).clamp(240., 400.);
                                w.save_preferences();
                            });
                        }
                    })
                    .with_state(&self.inspector_split)
                    .child(resizable_panel().child(self.workbench.clone()))
                    .child(
                        resizable_panel()
                            .size(px(inspector_width))
                            .size_range(px(240.)..px(400.))
                            .child(insp),
                    )
                    .into_any_element()
            }
        } else {
            self.workbench.clone().into_any_element()
        };

        let ws_drop = self.ws.clone();

        v_flex()
            .id(("project-detail-root", pid.as_u128() as u64))
            .size_full()
            .bg(cx.theme().background)
            .on_drop::<ExternalPaths>(move |paths, _, cx| {
                drop_firmware(&ws_drop, pid, paths, cx);
            })
            .child(quick_bar)
            .child(div().flex_1().overflow_hidden().child(main_area))
            .into_any_element()
    }
}

pub(super) fn drop_firmware(
    ws_drop: &Entity<Workspace>,
    pid: Uuid,
    paths: &ExternalPaths,
    cx: &mut gpui_kit::App,
) {
    if let Some(first) = paths.0.iter().find(|p| {
        p.extension().is_some_and(|e| {
            e.eq_ignore_ascii_case("elf")
                || e.eq_ignore_ascii_case("hex")
                || e.eq_ignore_ascii_case("bin")
        })
    }) {
        let file = first.clone();
        ws_drop.update(cx, |w, cx| {
            if pid.is_nil() {
                w.open_flash_target(pid, cx);
            }
            w.request_confirmed_safety_action(
                pid,
                PendingSafetyAction::FlashFile {
                    file,
                    standalone: true,
                },
                cx,
            );
        });
    }
}
