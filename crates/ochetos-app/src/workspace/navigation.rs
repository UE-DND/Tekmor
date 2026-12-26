use super::{ConsoleKind, ConsolePane, Context, Page, ProjectState, Target, Workspace, output};

impl Workspace {
    pub fn toggle_sidebar(&mut self, cx: &mut Context<'_, Self>) {
        self.store.data_mut().sidebar_visible.toggle();
        self.save_preferences();
        cx.notify();
    }

    pub fn toggle_inspector(&mut self, cx: &mut Context<'_, Self>) {
        if !matches!(self.active_page, Page::Project(_)) {
            return;
        }
        self.store.data_mut().inspector_visible.toggle();
        self.save_preferences();
        cx.notify();
    }

    pub fn toggle_workbench_split(&mut self, cx: &mut Context<'_, Self>) {
        if !matches!(self.active_page, Page::Project(_)) {
            return;
        }
        self.store.data_mut().workbench_layout.toggle_split();
        self.save_preferences();
        cx.notify();
    }

    pub(super) fn default_page(&self) -> Page {
        self.store
            .data()
            .projects
            .first()
            .map_or(Page::Devices, |p| Page::Project(p.id))
    }

    pub const fn active_target(&self) -> Option<Target> {
        match self.active_page {
            Page::Project(id) => Some(Target::Project(id)),
            Page::Serial => Some(Target::Serial),
            Page::Flash => Some(Target::Flash),
            _ => None,
        }
    }

    /// Standalone views never change the saved project layout.
    pub const fn active_pane(&self) -> ConsolePane {
        match self.active_page {
            Page::Serial => ConsolePane::Serial,
            Page::Flash => ConsolePane::BuildLog,
            _ => self.store.data().workbench_layout.active_pane,
        }
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut output::ConsoleTabState> {
        if self.active_page == Page::Toolchains {
            return Some(&mut self.tool_log);
        }
        let id = self.active_target()?;
        let kind = ConsoleKind::from_pane(self.active_pane())?;
        self.console_tab_mut(kind, Some(id))
    }

    pub fn show_pane(
        &mut self,
        pane: ochetos_workbench::layout::ConsolePane,
        cx: &mut Context<'_, Self>,
    ) {
        if !matches!(self.active_page, Page::Project(_)) {
            return;
        }
        self.store.data_mut().workbench_layout.select(pane, true);
        self.save_preferences();
        cx.notify();
    }

    pub fn visible_project(&self) -> Option<&ProjectState> {
        let Page::Project(id) = self.active_page else {
            return None;
        };
        self.project(id)
    }
    /// Focus an existing monitor without taking its port or changing another session.
    pub fn open_monitor(&mut self, port: &str, cx: &mut Context<'_, Self>) {
        match self.monitor_owner(port) {
            Some(Target::Project(id)) => {
                self.navigate(Page::Project(id), cx);
                self.show_pane(ConsolePane::Serial, cx);
            }
            Some(_) => self.navigate(Page::Serial, cx),
            None if self.serial.monitor.session.is_connected() => {
                self.report_error(super::l10n::tr("error.disconnectMonitor"), cx);
            }
            None => {
                self.update_target_prefs(Target::Serial, cx, |state| {
                    state.auto_selection.record_manual_monitor_port(Some(port));
                    state.prefs.selected_monitor_port = Some(port.to_owned());
                });
                self.navigate(Page::Serial, cx);
            }
        }
    }

    /// Change the visible page and persist it as the next launch destination.
    pub fn navigate(&mut self, section: Page, cx: &mut Context<'_, Self>) {
        if let Page::Project(id) = section {
            if self.project(id).is_none() {
                return;
            }

            let recent = &mut self.store.data_mut().recent_projects;
            recent.retain(|other| *other != id);
            recent.insert(0, id);
        }
        self.store.data_mut().last_page = Some(section.clone());

        self.active_page = section;
        match self.active_page {
            Page::Project(id) => self.load_project(id, cx),
            #[cfg(not(test))]
            Page::Settings => self.run_cli_task(super::CliTask::Refresh, cx),
            _ => {}
        }
        self.save_preferences();
        cx.notify();
    }
}
