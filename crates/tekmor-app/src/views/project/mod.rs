use super::PanelAnimation;
use crate::workspace::commands;
use gpui_kit::Div;
use tekmor_core::stm32_workflow::WorkflowAction;
mod toolbar;
use crate::components::workbench::WorkbenchView;
mod inspector;
use crate::workspace::Target;
use crate::workspace::Workspace;
use gpui_kit::component::{
    ActiveTheme, ResizableState, h_flex, h_resizable, resizable_panel, v_flex,
};
use gpui_kit::{
    AnyElement, Context, Entity, ExternalPaths, IntoElement, Render, Window, div, prelude::*, px,
};
use uuid::Uuid;

pub struct ProjectPage {
    project_id: Uuid,
    pub directory: std::path::PathBuf,
    ws: Entity<Workspace>,
    pub workbench: Entity<WorkbenchView>,
    animation: PanelAnimation,
    inspector_split: Entity<ResizableState>,
}

impl ProjectPage {
    pub fn new(
        project_id: Uuid,
        ws: Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let workbench =
            cx.new(|cx| WorkbenchView::new(Target::Project(project_id), ws.clone(), window, cx));
        let inspector_split = cx.new(|_| ResizableState::default());
        #[expect(
            clippy::expect_used,
            reason = "ProjectPage is only constructed for an open project"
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

impl Render for ProjectPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let inspector_visible = self.ws.read(cx).store.data().inspector_visible;
        let fraction = self.animation.fraction(inspector_visible, window, cx);
        let ws = self.ws.read(cx);
        let pid = self.project_id;
        let inspector_width = ws.store.data().inspector_width;

        let quick_bar = toolbar::render_toolbar(
            ws,
            window.viewport_size().width < px(1180.),
            pid,
            &self.ws,
            cx,
        );
        let inspector_el = (inspector_visible || self.animation.transition.is_some())
            .then(|| inspector::render_project_inspector(ws, pid, self.ws.clone(), cx));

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
                super::flash::drop_firmware(&ws_drop, Target::Project(pid), paths, cx);
            })
            .child(quick_bar)
            .when_some(ws.flash_conflict(pid), |d, msg| {
                d.child(div().px(px(12.)).child(crate::ui::caption(msg, cx)))
            })
            .child(div().flex_1().overflow_hidden().child(main_area))
            .into_any_element()
    }
}

/// Attach only the active project's shortcuts to the window dispatch path.
pub(super) fn bind_actions(root: Div, id: Uuid, ws: &Entity<Workspace>) -> Div {
    let build = ws.clone();
    let run = ws.clone();
    let inspector = ws.clone();
    let split = ws.clone();
    super::serial::bind_actions(root, Target::Project(id), ws)
        .on_action(move |_: &commands::BuildProject, _, cx| {
            build.update(cx, |w, cx| {
                w.run_workflow(id, WorkflowAction::Build, None, None, cx);
            });
        })
        .on_action(move |_: &commands::BuildAndFlash, _, cx| {
            run.update(cx, |w, cx| {
                w.run_workflow(id, WorkflowAction::Run, None, None, cx);
            });
        })
        .on_action(move |_: &commands::ToggleInspector, _, cx| {
            inspector.update(cx, Workspace::toggle_inspector);
        })
        .on_action(move |_: &commands::ToggleWorkbench, _, cx| {
            split.update(cx, Workspace::toggle_workbench_split);
        })
}
