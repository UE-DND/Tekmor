use super::{
    CancelToken, Context, CubeBundle, CubeCLI, CubeInstallation, DownloadProgress, InstallOutcome,
    PendingToolchainModal, ReleaseArtifact, Result, TekmorError, ToolLog, UpdateAvailability,
    UpdateStatus, Workspace, l10n, theme, updater,
};

impl Workspace {
    pub fn refresh_tool_status(&mut self, cx: &mut Context<'_, Self>) {
        self.cube_cli = match self.cube_install.cli() {
            Ok(cli) => cli,
            Err(e) => {
                self.tool_status = None;
                self.cube_cli = None;
                return self.report_error(e, cx);
            }
        };
        let Some(cli) = self.cube_cli.clone() else {
            self.tool_status = None;
            return;
        };
        self.spawn_thread(
            move || cli.tool_status(&CancelToken::new()),
            |w, res, cx| match res {
                Ok(status) => {
                    w.tool_status = Some(status);
                    w.discover_if_ready(cx);
                }
                Err(err) => w.set_banner(theme::CalloutKind::Warning, err.to_string()),
            },
        );
        cx.notify();
    }

    pub fn refresh_online_bundles(&self, cx: &mut Context<'_, Self>) {
        let Some(cli) = self.cube_cli.clone() else {
            return;
        };
        let log = tekmor_core::command_runner::noop_log();
        self.spawn_thread(
            move || cli.latest_online_bundles(&CancelToken::new(), &log),
            |w, res, _| match res {
                Ok(bundles) => w.online_bundles = bundles,
                Err(err) => w.set_banner(theme::CalloutKind::Warning, err.to_string()),
            },
        );
        cx.notify();
    }

    fn spawn_toolchain_op(
        &mut self,
        label: String,
        cx: &mut Context<'_, Self>,
        op: impl FnOnce(&CancelToken, &ToolLog) -> Result<()> + Send + 'static,
    ) {
        if self.busy() {
            return;
        }
        self.tool_log.auto_follow = true;
        self.tool_op_seq = self.tool_op_seq.wrapping_add(1);
        let (task_id, cancel) = self.start_task(label, None, true);
        let log = self
            .event_tx
            .log_sink(|w, batch| w.tool_log.append_batch(&batch));
        self.spawn_thread(
            move || op(&cancel, &log),
            move |w, result, cx| {
                if w.active_task.as_ref().is_some_and(|t| t.id == task_id) {
                    w.active_task = None;
                }
                match result {
                    Ok(()) => {
                        w.set_banner(
                            theme::CalloutKind::Success,
                            l10n::tr("tools.status.installed"),
                        );
                        w.refresh_tool_status(cx);
                        w.refresh_online_bundles(cx);
                    }
                    Err(TekmorError::Cancelled) => {
                        w.set_banner(theme::CalloutKind::Neutral, l10n::tr("status.cancelled"));
                        w.refresh_tool_status(cx);
                    }
                    Err(err) => {
                        w.set_banner(theme::CalloutKind::Danger, err.to_string());
                        w.refresh_tool_status(cx);
                    }
                }
            },
        );
        cx.notify();
    }

    pub fn prepare_all_tools(&mut self, cx: &mut Context<'_, Self>) {
        let install_dir = self.cube_install.directory.clone();
        let label = if self.cube_cli.is_none() {
            l10n::tr("tools.action.installAll")
        } else {
            l10n::tr("tools.action.installMissing")
        };
        self.spawn_toolchain_op(label, cx, move |cancel, log| {
            CubeInstallation::new(install_dir).prepare_all_tools(cancel, log)
        });
    }

    pub fn request_bundle_update(
        &mut self,
        bundle: &CubeBundle,
        target_version: &str,
        cx: &mut Context<'_, Self>,
    ) {
        if bundle.name == "gnu-tools-for-stm32"
            && bundle.installed
            && let (Some(cur_m), Some(new_m)) = (
                CubeCLI::major_version(&bundle.version),
                CubeCLI::major_version(target_version),
            )
            && new_m > cur_m
        {
            self.pending_toolchain_modal = Some(PendingToolchainModal::GccMajorUpgrade {
                name: bundle.name.clone(),
                target_version: target_version.to_string(),
                current_major: cur_m,
                new_major: new_m,
            });
            cx.notify();
            return;
        }
        self.execute_bundle_update(bundle.name.clone(), target_version.to_string(), cx);
    }

    pub fn execute_bundle_update(
        &mut self,
        name: String,
        version: String,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(cli) = self.cube_cli.clone() else {
            return;
        };
        self.spawn_toolchain_op(format!("{name} -> {version}"), cx, move |cancel, log| {
            cli.update_bundle(&name, &version, cancel, log)
        });
    }

    pub fn execute_restore_bundle(
        &mut self,
        previous: CubeBundle,
        current: CubeBundle,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(cli) = self.cube_cli.clone() else {
            return;
        };
        self.spawn_toolchain_op(
            format!("{} -> {}", previous.name, previous.version),
            cx,
            move |cancel, log| cli.restore_previous_bundle(&previous, &current, cancel, log),
        );
    }

    pub fn execute_remove_obsolete(
        &mut self,
        bundles: Vec<CubeBundle>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(cli) = self.cube_cli.clone() else {
            return;
        };
        self.spawn_toolchain_op(
            l10n::tr("tools.action.removeOldVersions"),
            cx,
            move |cancel, log| cli.remove_obsolete_bundles(&bundles, cancel, log),
        );
    }

    pub fn check_for_updates(&mut self, cx: &mut Context<'_, Self>) {
        if !self.updater.can_check() {
            return;
        }
        let Some(public_key_b64) = self.updater.public_key_b64.clone() else {
            self.updater.status = UpdateStatus::Unavailable;
            return;
        };
        self.updater.status = UpdateStatus::Checking;
        let manifest_url = self.updater.manifest_url.clone();
        let current = self.updater.current_version.clone();
        self.spawn_thread(
            move || updater::check_for_updates(&manifest_url, &public_key_b64, &current),
            |w, res, _| match res {
                Ok(availability) => {
                    w.updater.status = UpdateStatus::Idle;
                    let skipped = w.store.data().skipped_update_version.as_deref();
                    let suppressed = match &availability {
                        UpdateAvailability::Downloadable { version, .. }
                        | UpdateAvailability::Announcement { version, .. } => {
                            skipped == Some(version.as_str())
                        }
                        UpdateAvailability::UpToDate => false,
                    };
                    w.updater.availability = (!suppressed).then_some(availability);
                }
                Err(failure) => w.updater.status = UpdateStatus::Failed(failure),
            },
        );
        cx.notify();
    }

    pub fn download_and_stage_update(
        &mut self,
        version: String,
        artifact: ReleaseArtifact,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.updater.can_check() {
            return;
        }
        let cancel = CancelToken::new();
        let cancel_done = cancel.clone();
        self.updater.download_cancel = Some(cancel.clone());
        self.updater.status = UpdateStatus::Downloading {
            received: 0,
            expected: (artifact.size > 0).then_some(artifact.size),
        };
        let tx_prog = self.event_tx.clone();
        self.spawn_thread(
            move || {
                let mut last_progress = None;
                updater::download_and_verify_artifact(&artifact, &version, &cancel, |progress| {
                    if matches!(progress, DownloadProgress::Downloading { .. }) {
                        let now = std::time::Instant::now();
                        if last_progress.is_some_and(|last| {
                            now.duration_since(last) < std::time::Duration::from_millis(50)
                        }) {
                            return;
                        }
                        last_progress = Some(now);
                    }
                    tx_prog.post(move |w, _| {
                        w.updater.status = match progress {
                            DownloadProgress::Downloading { received, expected } => {
                                UpdateStatus::Downloading { received, expected }
                            }
                            DownloadProgress::Verifying => UpdateStatus::Verifying,
                        };
                    });
                })
            },
            move |w, res, _| {
                w.updater.download_cancel = None;
                if cancel_done.is_cancelled() {
                    if let Ok(path) = res
                        && let Err(err) = std::fs::remove_file(&path)
                    {
                        eprintln!("Failed to remove {}: {err}", path.display());
                    }
                    w.updater.status = UpdateStatus::Idle;
                    return;
                }
                match res {
                    Ok(path) => {
                        w.updater.staged_package = Some(path);
                        w.updater.status = UpdateStatus::WaitingToRestart;
                    }
                    Err(failure) => w.updater.status = UpdateStatus::Failed(failure),
                }
            },
        );
        cx.notify();
    }

    pub fn cancel_update_download(&mut self, cx: &mut Context<'_, Self>) {
        self.updater.cancel_download();
        cx.notify();
    }

    pub fn launch_update(&mut self, cx: &mut Context<'_, Self>) {
        if self.busy() || !self.updater.can_restart() {
            return;
        }
        let Some(path) = self.updater.staged_package.clone() else {
            return;
        };
        let handoff = self.updater.installer_handoff.clone();
        self.updater.status = UpdateStatus::Installing;
        self.spawn_thread(
            move || updater::launch_staged_installer(&path, &handoff),
            |w, result, cx| match result {
                Ok(InstallOutcome::QuitToRelaunch) => {
                    w.updater.staged_package = None;
                    w.updater.availability = None;
                    w.updater.status = UpdateStatus::Idle;
                    w.disconnect_for_quit(cx);
                    cx.quit();
                }
                Ok(InstallOutcome::Completed) => {
                    w.updater.staged_package = None;
                    w.updater.availability = None;
                    w.updater.status = UpdateStatus::Idle;
                    w.set_banner(
                        theme::CalloutKind::Success,
                        l10n::tr("settings.updates.opened"),
                    );
                }
                Err(e) => w.updater.status = UpdateStatus::Failed(e),
            },
        );
        cx.notify();
    }

    pub fn refresh_cli_status(&self, _cx: &mut Context<'_, Self>) {
        use tekmor_core::cli_support::{
            SkillTarget, cli_install_status, skill_install_status, skill_target_dir,
        };
        self.spawn_thread(
            || {
                let cli = cli_install_status();
                let skill = skill_target_dir(SkillTarget::Agents).map(|d| skill_install_status(&d));
                (cli, skill)
            },
            |w, (cli, skill), _| {
                w.cli_status = Some(cli);
                w.skill_status = Some(skill);
            },
        );
    }

    #[cfg(target_os = "macos")]
    pub fn install_cli_command(&mut self, cx: &mut Context<'_, Self>) {
        use std::path::Path;
        use tekmor_core::cli_support::{
            MACOS_CLI_LINK_PATH, cli_executable_path, install_cli_symlink,
        };
        if self.cli_installing {
            return;
        }
        let Some(cli_path) = cli_executable_path() else {
            return self.report_error(l10n::tr("settings.cli.bundledMissing"), cx);
        };
        self.cli_installing = true;
        self.spawn_thread(
            move || install_cli_symlink(&cli_path, Path::new(MACOS_CLI_LINK_PATH)),
            |w, result, cx| {
                w.cli_installing = false;
                match result {
                    Ok(Some(path)) => {
                        w.set_banner(
                            theme::CalloutKind::Success,
                            l10n::tr_args(
                                "settings.cli.installedNotice",
                                &[&path.display().to_string()],
                            ),
                        );
                    }
                    Ok(None) => {}
                    Err(err) => w.set_banner(theme::CalloutKind::Danger, err.to_string()),
                }
                w.refresh_cli_status(cx);
            },
        );
        cx.notify();
    }

    pub fn install_agent_skill(&mut self, cx: &mut Context<'_, Self>) {
        use tekmor_core::cli_support::{SkillTarget, install_skill, skill_target_dir};
        if self.skill_installing {
            return;
        }
        self.skill_installing = true;
        self.spawn_thread(
            || {
                let dir = skill_target_dir(SkillTarget::Agents)?;
                install_skill(&dir, true)?;
                Ok::<_, TekmorError>(dir)
            },
            |w, result, cx| {
                w.skill_installing = false;
                match result {
                    Ok(dir) => {
                        w.set_banner(
                            theme::CalloutKind::Success,
                            l10n::tr_args("cli.skillInstalled", &[&dir.display().to_string()]),
                        );
                    }
                    Err(err) => w.set_banner(theme::CalloutKind::Danger, err.to_string()),
                }
                w.refresh_cli_status(cx);
            },
        );
        cx.notify();
    }
}
