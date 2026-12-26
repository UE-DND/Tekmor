use super::{
    CancelToken, ChipConnection, ChipInformation, ChipReadStatus, Context, CubeProgrammer,
    DFUDevice, DeviceDiscovery, FlashMethod, HardwareSelectionState, HashSet, OchetosError,
    OptionBytesInfo, PendingOptionBytes, Result, STLinkProbe, SelectionScope, SerialDevice, Target,
    ToolLog, Workspace, l10n, theme,
};

impl Workspace {
    fn read_inventory(&mut self) -> Result<()> {
        (self.serial_devices, self.probes, self.dfu_devices) = (
            DeviceDiscovery::serial()?,
            DeviceDiscovery::probes()?,
            DeviceDiscovery::dfu_devices()?,
        );
        Ok(())
    }

    pub fn refresh_hardware(&mut self) {
        // Reconcile only a complete snapshot. An enumeration error must not
        // erase a manual selection or look like an unplug event.
        if let Err(err) = self.read_inventory() {
            self.set_banner(theme::CalloutKind::Danger, err.to_string());
            return;
        }

        let mut active_ids: HashSet<u64> = self.probes.iter().map(|p| p.id).collect();
        active_ids.extend(self.dfu_devices.iter().map(|d| d.id));
        self.chip_readings.retain_connections(&active_ids);

        let mut changed = Vec::new();
        for (owner, p, scope, connected) in self
            .projects
            .iter_mut()
            .map(|p| {
                (
                    Target::Project(p.entry.id),
                    &mut p.state,
                    SelectionScope::ALL,
                    p.monitor.session.is_connected(),
                )
            })
            .chain([
                (
                    Target::Flash,
                    &mut self.flash.state,
                    SelectionScope::FLASH,
                    false,
                ),
                (
                    Target::Serial,
                    &mut self.serial.state,
                    SelectionScope::MONITOR,
                    self.serial.monitor.session.is_connected(),
                ),
            ])
        {
            let state = p.selection_state();
            let resolved = p.auto_selection.resolve(
                &state,
                &self.serial_devices,
                &self.probes,
                &self.dfu_devices,
                scope,
                connected,
            );
            if state != resolved {
                p.apply_selection_state(resolved);
                changed.push(owner);
            }
        }
        for owner in changed {
            self.persist_target_prefs(owner);
        }
    }

    /// Return the monitor that owns this port, even when its page is hidden.
    pub fn monitor_owner(&self, port: &str) -> Option<Target> {
        self.projects
            .iter()
            .map(|p| (Target::Project(p.entry.id), &p.monitor.session))
            .chain([(Target::Serial, &self.serial.monitor.session)])
            .find_map(|(id, s)| (s.active_port.as_deref() == Some(port)).then_some(id))
    }

    pub fn owner_label(&self, id: Target) -> String {
        match id {
            Target::Project(pid) => self.project(pid).map_or_else(
                || l10n::tr("error.projectFolderMissing"),
                |p| p.entry.name.clone(),
            ),
            Target::Serial => l10n::tr("pane.serial"),
            Target::Flash => l10n::tr("action.flashFirmware"),
        }
    }

    /// Report the selected UART port conflict before initiating any hardware access.
    pub fn flash_conflict(&self, id: impl Into<Target>) -> Option<String> {
        let p = self.target(id)?;
        if p.prefs.configuration.flash != FlashMethod::Uart {
            return None;
        }
        self.port_conflict(p.prefs.selected_flash_port.as_deref()?)
    }

    /// Report a selected UART conflict and return whether the target is blocked.
    pub fn report_flash_conflict(
        &mut self,
        id: impl Into<Target>,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        self.flash_conflict(id).is_some_and(|err| {
            self.report_error(err, cx);
            true
        })
    }
    /// An operation keeps its reservation while identification awaits confirmation.
    pub fn port_conflict(&self, port: &str) -> Option<String> {
        let owner = if let Some(id) = self.monitor_owner(port) {
            self.owner_label(id)
        } else if let Some(task) = &self.active_task
            && task.uart_port.as_deref() == Some(port)
        {
            task.owner
                .map_or_else(|| task.label.clone(), |id| self.owner_label(id))
        } else if let Some(pending) = &self.pending_confirmation
            && uart_port(&pending.connection) == Some(port)
        {
            self.owner_label(pending.target)
        } else {
            return None;
        };
        Some(l10n::tr_args("error.portOccupied", &[port, &owner]))
    }
    fn spawn_chip_read<T: Send + 'static>(
        &mut self,
        conn: ChipConnection,
        cx: &mut Context<'_, Self>,
        work: impl FnOnce(
            CubeProgrammer,
            &ChipConnection,
            &ochetos_core::project::FlashOptions,
            &CancelToken,
            &ToolLog,
        ) -> T
        + Send
        + 'static,
        finish: impl FnOnce(&mut Self, u64, T) + Send + 'static,
    ) {
        let Some(cli) = self.cube_cli.clone() else {
            return self.report_error(l10n::tr("core.workflow.requireCube"), cx);
        };
        let id = conn.id();
        if self.busy() || !self.reading_chips.insert(id) {
            return;
        }
        let options = self
            .active_target()
            .and_then(|id| self.target(id))
            .map_or_default(|p| p.prefs.configuration.flash_options.clone());
        let log = ochetos_core::command_runner::noop_log();
        self.spawn_thread(
            move || {
                work(
                    CubeProgrammer::new(cli),
                    &conn,
                    &options,
                    &CancelToken::new(),
                    &log,
                )
            },
            move |w, res, _| {
                w.reading_chips.remove(&id);
                finish(w, id, res);
            },
        );
        cx.notify();
    }

    pub fn read_chip_info(&mut self, conn: ChipConnection, cx: &mut Context<'_, Self>) {
        self.spawn_chip_read(
            conn,
            cx,
            |prog, conn, options, cancel, log| match prog.read(conn, options, cancel, log) {
                Ok(chip) => ChipReadStatus::Ready(chip),
                Err(err) => ChipReadStatus::Failed(err.to_string()),
            },
            |w, id, status| {
                w.chip_readings.insert(id, status);
            },
        );
    }

    pub fn read_option_bytes(&mut self, conn: ChipConnection, cx: &mut Context<'_, Self>) {
        self.spawn_chip_read(
            conn,
            cx,
            |prog, conn, options, cancel, log| {
                let chip = prog.read(conn, options, cancel, log)?;
                let info = prog.read_option_bytes(conn, options, cancel, log)?;
                Ok((chip, info))
            },
            |w, _, res: Result<(ChipInformation, OptionBytesInfo)>| match res {
                Ok((chip, info)) => {
                    w.pending_option_bytes = Some(PendingOptionBytes { chip, info });
                }
                Err(err) => w.set_banner(theme::CalloutKind::Danger, err.to_string()),
            },
        );
    }

    pub fn resolve_connection(&self, id: impl Into<Target>) -> Result<(ChipConnection, usize)> {
        let proj = self
            .target(id)
            .ok_or_else(|| OchetosError::tr("core.workflow.openProjectFirst"))?;
        let sel = proj.selection_state();
        select_connection_from_inventory(
            proj.prefs.configuration.flash,
            &sel,
            &self.serial_devices,
            &self.probes,
            &self.dfu_devices,
        )
    }
}
pub(super) fn uart_port(conn: &ChipConnection) -> Option<&str> {
    match conn {
        ChipConnection::Uart(d) => Some(&d.id),
        _ => None,
    }
}

pub fn select_connection_from_inventory(
    method: FlashMethod,
    sel: &HardwareSelectionState,
    serial_devices: &[SerialDevice],
    probes: &[STLinkProbe],
    dfu_devices: &[DFUDevice],
) -> Result<(ChipConnection, usize)> {
    match method {
        FlashMethod::Swd => {
            if probes.is_empty() {
                return Err(OchetosError::tr("issue.noSTLink"));
            }
            let p = probes
                .iter()
                .find(|p| Some(p.id) == sel.selected_probe_id)
                .ok_or_else(|| OchetosError::tr("issue.selectSTLink"))?;
            if !p.can_identify(probes) {
                return Err(OchetosError::tr("issue.ambiguousSTLink"));
            }
            Ok((ChipConnection::Swd(p.clone()), probes.len()))
        }
        FlashMethod::Dfu => {
            if dfu_devices.is_empty() {
                return Err(OchetosError::tr("issue.noDFU"));
            }
            let d = dfu_devices
                .iter()
                .find(|d| Some(d.id) == sel.selected_dfu_id)
                .ok_or_else(|| OchetosError::tr("issue.selectDFU"))?;
            if !d.can_identify(dfu_devices) {
                return Err(OchetosError::tr("issue.ambiguousDFU"));
            }
            Ok((ChipConnection::Dfu(d.clone()), dfu_devices.len()))
        }
        FlashMethod::Uart => {
            if serial_devices.is_empty() {
                return Err(OchetosError::tr("issue.noSerialPort"));
            }
            let port = sel
                .flash_port
                .as_ref()
                .ok_or_else(|| OchetosError::tr("quickbar.selectFlashPort"))?;
            serial_devices
                .iter()
                .find(|d| &d.id == port)
                .map(|d| (ChipConnection::Uart(d.clone()), serial_devices.len()))
                .ok_or_else(|| OchetosError::tr("issue.serialDisconnected"))
        }
    }
}
