use super::{
    CancelToken, ChipConnection, ChipInformation, ChipReadStatus, ConfirmedTarget, Context,
    CubeCLI, CubeProgrammer, DFUDevice, DeviceDiscovery, FlashMethod, HardwareSelectionState,
    LineKind, OchetosError, Page, PathBuf, PendingHardwareConfirmation, PendingSafetyAction,
    Result, STLinkProbe, STM32Workflow, SerialDevice, Target, Uuid, WorkflowAction,
    WorkflowContext, WorkflowEvent, WorkflowInteraction, WorkflowOutcome, WorkflowStage, Workspace,
    WorkspaceEventTx, l10n, select_connection_from_inventory, theme, uart_port,
};

impl Workspace {
    fn check_connection(
        selected: &ChipConnection,
        confirmed: Option<&ChipConnection>,
    ) -> Result<()> {
        if confirmed.is_some_and(|c| c != selected) || !selected.present()? {
            return Err(OchetosError::tr("error.confirmedTargetChanged"));
        }
        Ok(())
    }

    /// Common enablement for toolbar, shortcut and console build requests.
    pub fn can_build(&self, id: Uuid, flash: bool) -> bool {
        !self.busy()
            && self
                .tool_status
                .as_ref()
                .is_some_and(|s| s.build_issue.is_none())
            && self.project(id).is_some_and(|p| {
                p.state.corrupt_prefs_error.is_none()
                    && p.state
                        .prefs
                        .configuration
                        .cmake
                        .target
                        .as_ref()
                        .is_some_and(|t| p.targets.contains(t))
            })
            && (!flash || self.can_program(id))
    }
    pub fn can_reset_flash(&self) -> bool {
        !self.busy()
            && matches!(
                self.resolve_connection(Target::Flash),
                Ok((ChipConnection::Swd(_), _))
            )
    }
    pub fn can_program(&self, id: impl Into<Target>) -> bool {
        let id = id.into();
        !self.busy()
            && self
                .tool_status
                .as_ref()
                .is_some_and(|s| s.programmer_issue.is_none())
            && self.resolve_connection(id).is_ok()
            && self.flash_conflict(id).is_none()
    }
    /// Capture the target and connection before passing work to the background queue.
    pub fn run_workflow(
        &mut self,
        target: impl Into<Target>,
        action: WorkflowAction,
        confirmed: Option<ConfirmedTarget>,
        explicit_connection: Option<&ChipConnection>,
        cx: &mut Context<'_, Self>,
    ) {
        let target = target.into();
        if self.busy() {
            return;
        }
        let Some(project) = self.target(target) else {
            return;
        };
        if let Some(err) = project.corrupt_prefs_error.clone() {
            return self.report_error(err, cx);
        }
        if let Target::Project(id) = target
            && matches!(action, WorkflowAction::Build | WorkflowAction::Run)
            && !self.can_build(id, matches!(action, WorkflowAction::Run))
        {
            if matches!(action, WorkflowAction::Run)
                && let Some(reason) = self.flash_conflict(id)
            {
                self.report_error(reason, cx);
            }
            return;
        }
        let building = matches!(
            action,
            WorkflowAction::Build
                | WorkflowAction::Run
                | WorkflowAction::Inspect
                | WorkflowAction::Reconfigure
        );
        if building && !matches!(target, Target::Project(_)) {
            return self.report_error(l10n::tr("core.workflow.openProjectFirst"), cx);
        }
        let needs_hardware = !building || matches!(action, WorkflowAction::Run);
        let selected_conn = if needs_hardware {
            let connection = match self.resolve_connection(target) {
                Ok((conn, _)) => conn,
                Err(e) => return self.report_error(e, cx),
            };
            if let Some(err) = uart_port(&connection).and_then(|port| self.port_conflict(port)) {
                return self.report_error(err, cx);
            }
            if let Err(e) = Self::check_connection(&connection, explicit_connection) {
                return self.report_error(e, cx);
            }
            if matches!(action, WorkflowAction::ResetTarget)
                && connection.flash_method() != FlashMethod::Swd
            {
                return self.report_error(l10n::tr("core.cube.requiresSWD"), cx);
            }
            Some(connection)
        } else {
            None
        };
        if matches!(target, Target::Project(_)) && !matches!(action, WorkflowAction::Inspect) {
            self.store
                .data_mut()
                .workbench_layout
                .select(ochetos_workbench::layout::ConsolePane::BuildLog, true);
        }
        let cube = self.cube_cli.clone();
        let path = match target {
            Target::Project(id) => {
                let Some(project) = self.project_mut(id) else {
                    return;
                };
                if building {
                    project.needs_discovery = false;
                }
                Some(project.entry.path.clone())
            }
            Target::Flash => None,
            Target::Serial => return,
        };
        let Some(proj) = self.target_mut(target) else {
            return;
        };

        let context = WorkflowContext {
            project: path,
            configuration: proj.prefs.configuration.clone(),
            cube,
            confirmed_target: confirmed,
            target_connection: selected_conn,
            configure_fresh: false,
        };
        let snapshot_sel = proj.selection_state();
        if !matches!(action, WorkflowAction::Inspect)
            && let Some(output) = self.console_tab_mut(super::ConsoleKind::Build, Some(target))
        {
            output.finish_stream();
        }
        let (task_id, cancel) = self.start_task(l10n::tr("status.preparing"), None, false);

        if let Some(task) = &mut self.active_task {
            task.owner = Some(target);
            task.uart_port = context
                .target_connection
                .as_ref()
                .and_then(uart_port)
                .map(str::to_owned);
        }
        let snapshot_devices = self.serial_devices.clone();
        let snapshot_probes = self.probes.clone();
        let snapshot_dfu = self.dfu_devices.clone();
        let cli_opt = self.cube_cli.clone();
        let tx = self.event_tx.clone();

        std::thread::spawn(move || {
            let log = if matches!(action, WorkflowAction::Inspect) {
                ochetos_core::command_runner::noop_log()
            } else {
                tx.log_sink(move |w, batch| {
                    if w.active_task.as_ref().is_some_and(|t| t.id == task_id)
                        && let Some(output) =
                            w.console_tab_mut(super::ConsoleKind::Build, Some(target))
                    {
                        output.append_batch(&batch);
                    }
                })
            };

            let interaction = HostInteraction {
                task_id,
                target,
                devices: snapshot_devices,
                probes: snapshot_probes,
                dfu: snapshot_dfu,
                sel: snapshot_sel,
                cli: cli_opt,
                tx,
            };

            let result =
                STM32Workflow::new().execute(action, &context, &interaction, &cancel, &log);
            interaction
                .tx
                .post(move |w, cx| w.finish_workflow(task_id, target, result, cx));
        });
        cx.notify();
    }

    pub fn dismiss_confirmation(&mut self, cx: &mut Context<'_, Self>) {
        if self.pending_confirmation.take().is_some() {
            cx.notify();
        }
    }

    /// Select a file without starting identification or changing project settings.
    pub fn select_firmware(&mut self, path: PathBuf, cx: &mut Context<'_, Self>) {
        self.flash.file = Some(path);
        self.navigate(Page::Flash, cx);
    }

    /// Clear the selected standalone firmware file.
    pub fn clear_firmware(&mut self, cx: &mut Context<'_, Self>) {
        if self.flash.file.take().is_some() {
            cx.notify();
        }
    }
    pub fn request_confirmed_safety_action(
        &mut self,
        target: impl Into<Target>,
        action: PendingSafetyAction,
        cx: &mut Context<'_, Self>,
    ) {
        let target = target.into();
        if self.busy() {
            return;
        }
        let Some(cli) = self.cube_cli.clone() else {
            return self.report_error(l10n::tr("core.workflow.requireCube"), cx);
        };
        if let PendingSafetyAction::FlashFile { file, .. } = &action
            && !file.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                ["bin", "elf", "axf", "hex", "out"]
                    .iter()
                    .any(|fmt| e.eq_ignore_ascii_case(fmt))
            })
        {
            return self.report_error(l10n::tr("core.image.invalidFile"), cx);
        }
        let conn = match self.resolve_connection(target) {
            Ok((c, _)) => c,
            Err(e) => return self.report_error(e, cx),
        };
        let Some(p) = self.target(target) else {
            return;
        };
        if let Some(err) = p.corrupt_prefs_error.clone() {
            return self.report_error(err, cx);
        }
        if let Err(e) = p.prefs.configuration.validate() {
            return self.report_error(e, cx);
        }
        let options = p.prefs.configuration.flash_options.clone();
        if let Some(err) = uart_port(&conn).and_then(|port| self.port_conflict(port)) {
            return self.report_error(err, cx);
        }
        let (task_id, cancel) = self.start_task(
            l10n::tr("status.readingChip"),
            Some(WorkflowStage::ReadingChip),
            false,
        );
        if let Some(task) = &mut self.active_task {
            task.owner = Some(target);
            task.uart_port = uart_port(&conn).map(str::to_owned);
        }
        let log = ochetos_core::command_runner::noop_log();
        self.spawn_thread(
            move || {
                CubeProgrammer::new(cli)
                    .identify_target(&conn, &options, &cancel, &log)
                    .and_then(|chip| {
                        cancel.check()?;
                        Ok((conn, chip))
                    })
            },
            move |w, result, cx| {
                w.finish_safety_identification(task_id, target, action, result, cx);
            },
        );
        cx.notify();
    }

    fn handle_workflow_event(&mut self, task_id: Uuid, target: Target, event: WorkflowEvent) {
        let Some(task) = self.active_task.as_mut().filter(|task| task.id == task_id) else {
            return;
        };
        match &event {
            WorkflowEvent::Stage(stage) => {
                task.stage = Some(stage.clone());
                task.blocks_quit = matches!(stage, WorkflowStage::Writing | WorkflowStage::Erasing);
            }
            WorkflowEvent::WriteEnded => {
                task.blocks_quit = false;
                task.stage = None;
            }
            _ => {}
        }
        if let WorkflowEvent::ChipRead(conn, chip) = event {
            self.chip_readings
                .insert(conn.id(), ChipReadStatus::Ready(*chip));
            return;
        }
        match event {
            WorkflowEvent::ApplicationStarted => task.started_application = true,
            WorkflowEvent::FlashProgress(fp) => task.last_flash_progress = Some(fp),
            _ => {}
        }
        let Target::Project(id) = target else {
            return;
        };
        let Some(proj) = self.project_mut(id) else {
            return;
        };
        match event {
            WorkflowEvent::ClearArtifact => {
                proj.last_artifact = None;
                proj.firmware_usage = None;
            }
            WorkflowEvent::Presets { names, selected } => {
                proj.presets = names;
                proj.state.prefs.configuration.cmake.configure_preset = selected;
                proj.targets.clear();
                self.persist_target_prefs(target);
            }
            WorkflowEvent::Targets { names, selected } => {
                proj.targets = names;
                proj.state.prefs.configuration.cmake.target = selected;
                self.persist_target_prefs(target);
            }
            WorkflowEvent::BuiltArtifact { path, usage } => {
                proj.last_artifact = Some(path);
                if let Some(u) = usage {
                    proj.firmware_usage = Some(u);
                }
            }
            WorkflowEvent::FirmwareUsage(usage) => proj.firmware_usage = Some(usage),

            _ => {}
        }
    }

    fn finish_workflow(
        &mut self,
        task_id: Uuid,
        target: Target,
        result: Result<WorkflowOutcome>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(task) = self.active_task.take_if(|task| task.id == task_id) else {
            return;
        };
        if let Some(output) = self.console_tab_mut(super::ConsoleKind::Build, Some(target)) {
            match result {
                Ok(outcome) => {
                    let kind = if outcome == WorkflowOutcome::AwaitingTarget {
                        LineKind::Warning
                    } else {
                        LineKind::Success
                    };
                    let text = match outcome {
                        WorkflowOutcome::Inspected(_) => String::new(),
                        WorkflowOutcome::AwaitingTarget => l10n::tr("status.selectTarget"),
                        WorkflowOutcome::Built(path) => {
                            l10n::tr_args("status.buildComplete", &[&path.display().to_string()])
                        }
                        WorkflowOutcome::TargetReset => l10n::tr("status.targetReset"),
                        WorkflowOutcome::FlashErased => l10n::tr("status.flashErased"),
                        WorkflowOutcome::FlashDumped { path, .. } => {
                            l10n::tr_args("status.flashDumped", &[&path.display().to_string()])
                        }
                        WorkflowOutcome::Flashed if task.started_application => {
                            l10n::tr("status.verifiedAndStarted")
                        }
                        WorkflowOutcome::Flashed
                            if task.last_flash_progress.is_some_and(|fp| {
                                fp.reset == ochetos_core::error::ResetState::Confirmed
                            }) =>
                        {
                            l10n::tr("status.verifiedAndReset")
                        }
                        WorkflowOutcome::Flashed => l10n::tr("status.verifiedNeedsReset"),
                    };
                    if !text.is_empty() {
                        output.append_direct(&text, kind);
                    }
                }
                Err(OchetosError::Cancelled) => {
                    output.append_direct(&l10n::tr("status.cancelled"), LineKind::Info);
                }
                Err(err) => {
                    output.append_direct(&err.to_string(), LineKind::Error);
                    self.set_banner(theme::CalloutKind::Danger, err.to_string());
                }
            }
        }
        self.discover_if_ready(cx);
    }

    fn finish_safety_identification(
        &mut self,
        task_id: Uuid,
        target: Target,
        action: PendingSafetyAction,
        result: Result<(ChipConnection, ChipInformation)>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(task) = self.active_task.as_ref().filter(|t| t.id == task_id) else {
            return;
        };
        let cancelled = task.cancel.is_cancelled();
        self.active_task = None;
        if cancelled {
            return;
        }
        match result {
            Ok((connection, chip)) => {
                let check = self
                    .resolve_connection(target)
                    .and_then(|(selected, _)| Self::check_connection(&selected, Some(&connection)));
                if let Err(error) = check {
                    return self.report_error(error, cx);
                }
                let require_bin_address = matches!(
                    &action,
                    PendingSafetyAction::FlashFile { file, .. }
                        if file.extension().is_some_and(|e| e.eq_ignore_ascii_case("bin"))
                );
                self.pending_confirmation = Some(PendingHardwareConfirmation {
                    target,
                    action,
                    connection,
                    chip,
                    require_bin_address,
                    address_input: String::new(),
                    error: None,
                });
            }
            Err(err) => {
                self.report_error(err, cx);
            }
        }
    }
}
struct HostInteraction {
    task_id: Uuid,
    target: Target,
    devices: Vec<SerialDevice>,
    probes: Vec<STLinkProbe>,
    dfu: Vec<DFUDevice>,
    sel: HardwareSelectionState,
    cli: Option<CubeCLI>,
    tx: WorkspaceEventTx,
}

impl WorkflowInteraction for HostInteraction {
    fn select_flash_connection(&self, method: FlashMethod) -> Result<(ChipConnection, usize)> {
        select_connection_from_inventory(method, &self.sel, &self.devices, &self.probes, &self.dfu)
    }

    fn prepare_programmer_connection(
        &self,
        connection: &ChipConnection,
        cancel: &CancelToken,
    ) -> Result<()> {
        cancel.check()?;
        let (selected, _) = select_connection_from_inventory(
            connection.flash_method(),
            &self.sel,
            &DeviceDiscovery::serial()?,
            &DeviceDiscovery::probes()?,
            &DeviceDiscovery::dfu_devices()?,
        )?;
        if &selected != connection {
            return Err(OchetosError::tr("error.confirmedTargetChanged"));
        }
        Ok(())
    }

    fn check_tools(&self, build: bool, programmer: bool, cancel: &CancelToken) -> Result<()> {
        let Some(ref cli) = self.cli else {
            return Err(OchetosError::tr("core.workflow.requireCube"));
        };
        let status = cli.tool_status(cancel)?;
        if build && let Some(issue) = status.build_issue {
            return Err(OchetosError::msg(issue));
        }
        if programmer && let Some(issue) = status.programmer_issue {
            return Err(OchetosError::msg(issue));
        }
        Ok(())
    }

    fn receive(&self, event: WorkflowEvent) {
        let (task_id, target) = (self.task_id, self.target);
        self.tx
            .post(move |w, _| w.handle_workflow_event(task_id, target, event));
    }
}

#[cfg(test)]
mod tests {
    use super::super::ProjectState;
    use super::{
        ChipConnection, ChipInformation, FlashMethod, OchetosError, Page, PendingSafetyAction,
        SerialDevice, Target, Uuid, WorkflowAction, WorkflowEvent, WorkflowOutcome, WorkflowStage,
        Workspace, l10n,
    };
    use crate::preferences::{PreferencesStore, ProjectPreferences, StoredProjectEntry};
    use gpui_kit::{AppContext, TestAppContext};

    #[gpui_kit::test]
    fn uart_reservations_survive_navigation_and_release_only_at_completion(
        cx: &mut TestAppContext,
    ) {
        let _guard = crate::lock_workspace_test();
        let root = std::env::temp_dir().join(format!("ochetos-reservation-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let _cleanup =
            std::mem::DropGuard::new(root.clone(), |dir| std::fs::remove_dir_all(dir).unwrap());
        let mut store = PreferencesStore::load_or_default(root.join("settings.json")).unwrap();
        store.data_mut().auto_check_updates = false;
        let ws = cx.new(|cx| Workspace::initialize(store, cx));
        ws.update(cx, |w, cx| {
            let id = Uuid::new_v4();
            let mut project = ProjectState::new(
                StoredProjectEntry {
                    id,
                    name: "Blink".into(),
                    path: root,
                },
                ProjectPreferences::default(),
                None,
            );
            project.needs_discovery = false;
            project.monitor.session.active_port = Some("COM3".into());
            project.state.prefs.configuration.flash = FlashMethod::Uart;
            project.state.prefs.selected_flash_port = Some("COM3".into());
            w.flash.state.prefs = project.state.prefs.clone();
            let device = SerialDevice {
                id: "COM3".into(),
                label: "COM3".into(),
                registry_id: 3,
                is_usb: true,
                product_name: None,
                usb_identity: None,
            };
            w.serial_devices = vec![device.clone()];
            w.projects.push(project);
            w.serial.state.prefs.selected_monitor_port = None;
            let blocked = [
                l10n::tr_args_with_lang(
                    "error.portOccupied",
                    &["COM3", "Blink"],
                    l10n::AppLanguage::English,
                ),
                l10n::tr_args_with_lang(
                    "error.portOccupied",
                    &["COM3", "Blink"],
                    l10n::AppLanguage::ZhHans,
                ),
            ];
            for target in [Target::Project(id), Target::Flash] {
                w.navigate(
                    if target == Target::Flash {
                        Page::Flash
                    } else {
                        Page::Project(id)
                    },
                    cx,
                );
                assert!(
                    w.flash_conflict(target)
                        .is_some_and(|msg| blocked.iter().any(|expected| expected == &msg))
                );
                w.run_workflow(
                    target,
                    WorkflowAction::DumpFlash("unused.bin".into()),
                    None,
                    None,
                    cx,
                );
                assert!(w.active_task.is_none());
                assert!(
                    w.status_notice
                        .as_ref()
                        .is_some_and(|(_, msg)| blocked.iter().any(|expected| expected == msg))
                );
                assert_eq!(w.monitor_owner("COM3"), Some(Target::Project(id)));
                assert_eq!(w.port_conflict("COM4"), None);
            }
            w.open_monitor("COM3", cx);
            assert_eq!(w.active_page, Page::Project(id));
            assert_eq!(
                w.active_pane(),
                ochetos_workbench::layout::ConsolePane::Serial
            );
            assert_eq!(w.serial.state.prefs.selected_monitor_port, None);
            w.projects[0].monitor.session.disconnect();
            let (task_id, _) =
                w.start_task("Identify".into(), Some(WorkflowStage::ReadingChip), false);
            let task = w.active_task.as_mut().unwrap();
            task.uart_port = Some("COM3".into());
            task.owner = Some(Target::Flash);
            let reserved = [l10n::AppLanguage::English, l10n::AppLanguage::ZhHans].map(|lang| {
                let owner = l10n::tr_with_lang("action.flashFirmware", lang);
                l10n::tr_args_with_lang("error.portOccupied", &["COM3", &owner], lang)
            });
            let is_reserved = |conflict: Option<String>| {
                conflict.is_some_and(|msg| reserved.iter().any(|expected| expected == &msg))
            };
            w.navigate(Page::Serial, cx);
            assert!(is_reserved(w.port_conflict("COM3")));
            let chip = ChipInformation {
                id: 1,
                name: None,
                flash_bytes: None,
                revision: None,
                bootloader: None,
                voltage: None,
                probe_serial_number: None,
            };
            // Install the post-identification state directly. Actual discovery requires hardware.
            w.active_task = None;
            w.pending_confirmation = Some(super::PendingHardwareConfirmation {
                target: Target::Flash,
                action: PendingSafetyAction::EraseFlash,
                connection: ChipConnection::Uart(device),
                chip,
                require_bin_address: false,
                address_input: String::new(),
                error: None,
            });
            assert!(is_reserved(w.port_conflict("COM3")));
            w.dismiss_confirmation(cx);
            assert_eq!(w.port_conflict("COM3"), None);
            let (next, cancel) = w.start_task("Write".into(), Some(WorkflowStage::Writing), true);
            let task = w.active_task.as_mut().unwrap();
            task.uart_port = Some("COM3".into());
            task.owner = Some(Target::Flash);
            w.stop_active_task(cx);
            assert!(!cancel.is_cancelled());
            w.finish_workflow(
                task_id,
                Target::Project(id),
                Ok(WorkflowOutcome::TargetReset),
                cx,
            );
            assert!(is_reserved(w.port_conflict("COM3")));
            w.handle_workflow_event(next, Target::Flash, WorkflowEvent::WriteEnded);
            w.stop_active_task(cx);
            assert!(cancel.is_cancelled());
            assert!(is_reserved(w.port_conflict("COM3")));
            w.finish_workflow(next, Target::Flash, Err(OchetosError::Cancelled), cx);
            assert_eq!(w.port_conflict("COM3"), None);
            assert_eq!(w.monitor_owner("COM3"), None);
            assert!(
                w.flash
                    .output
                    .buffer
                    .transcript()
                    .contains(&l10n::tr("status.cancelled"))
            );
            assert_eq!(w.projects[0].build.buffer.transcript(), "");
        });
    }
}
