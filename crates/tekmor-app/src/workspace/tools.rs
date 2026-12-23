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
        success_message: String,
        refresh_online: bool,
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
                        w.set_banner(theme::CalloutKind::Success, success_message);
                        w.refresh_tool_status(cx);
                        if refresh_online {
                            w.refresh_online_bundles(cx);
                        }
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
        self.spawn_toolchain_op(
            label,
            l10n::tr("tools.status.installed"),
            true,
            cx,
            move |cancel, log| CubeInstallation::new(install_dir).prepare_all_tools(cancel, log),
        );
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
        self.spawn_toolchain_op(
            format!("{name} -> {version}"),
            l10n::tr("tools.status.installed"),
            true,
            cx,
            move |cancel, log| cli.update_bundle(&name, &version, cancel, log),
        );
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
            l10n::tr("tools.status.installed"),
            true,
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
            l10n::tr("tools.status.obsoleteRemoved"),
            false,
            cx,
            move |cancel, log| cli.remove_obsolete_bundles(&bundles, cancel, log),
        );
    }

    pub fn execute_uninstall_bundle(
        &mut self,
        name: String,
        expected: Vec<CubeBundle>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(cli) = self.cube_cli.clone() else {
            return;
        };
        let label = l10n::tr_args("tools.action.uninstallingBundle", &[&name]);
        let success_message = l10n::tr_args("tools.status.uninstalled", &[&name]);
        self.spawn_toolchain_op(label, success_message, false, cx, move |cancel, log| {
            cli.uninstall_bundle(&name, &expected, cancel, log)
        });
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

    #[cfg(any(not(test), target_os = "macos"))]
    pub fn refresh_cli_status(&self, _cx: &mut Context<'_, Self>) {
        use tekmor_core::cli_support::{
            SkillTarget, cli_install_status, skill_install_status, skill_target_dir,
        };
        self.spawn_thread(
            || {
                let cli = cli_install_status();
                let skill =
                    skill_target_dir(SkillTarget::Agents).and_then(|d| skill_install_status(&d));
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
            CliInstallStatus, MACOS_CLI_LINK_PATH, SkillTarget, cli_executable_path,
            install_cli_symlink, install_skill, skill_target_dir,
        };
        if self.cli_action != super::CliActionState::Idle {
            return;
        }
        let installed_link = match self.cli_status.as_ref() {
            Some(CliInstallStatus::Installed { path, .. }) => Some(path.clone()),
            _ => None,
        };
        let cli_path = if installed_link.is_some() {
            None
        } else {
            let Some(path) = cli_executable_path() else {
                return self.report_error(l10n::tr("settings.cli.bundledMissing"), cx);
            };
            Some(path)
        };
        self.cli_action = super::CliActionState::Installing;
        self.spawn_thread(
            move || {
                let link_path = if let Some(path) = installed_link {
                    path
                } else {
                    let Some(cli_path) = cli_path.as_deref() else {
                        return Ok(None);
                    };
                    let Some(link_path) =
                        install_cli_symlink(cli_path, Path::new(MACOS_CLI_LINK_PATH))?
                    else {
                        return Ok(None);
                    };
                    link_path
                };
                let skill_res = skill_target_dir(SkillTarget::Agents).and_then(|dir| {
                    install_skill(&dir, true)?;
                    Ok(dir)
                });
                Ok::<_, TekmorError>(Some((link_path, skill_res)))
            },
            |w, result, cx| {
                w.cli_action = super::CliActionState::Idle;
                match result {
                    Ok(Some((cli_path, Ok(skill_dir)))) => {
                        w.set_banner(
                            theme::CalloutKind::Success,
                            l10n::tr_args(
                                "settings.cli.installedNotice",
                                &[
                                    &cli_path.display().to_string(),
                                    &skill_dir.display().to_string(),
                                ],
                            ),
                        );
                    }
                    Ok(Some((cli_path, Err(skill_err)))) => {
                        w.set_banner(
                            theme::CalloutKind::Danger,
                            l10n::tr_args(
                                "settings.cli.skillInstallFailed",
                                &[&cli_path.display().to_string(), &skill_err.to_string()],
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

    #[cfg(target_os = "macos")]
    pub fn uninstall_cli_command(&mut self, cx: &mut Context<'_, Self>) {
        use std::path::Path;
        use tekmor_core::cli_support::{
            MACOS_CLI_LINK_PATH, SkillTarget, skill_target_dir, uninstall_cli_symlink,
            uninstall_skill,
        };
        if self.cli_action != super::CliActionState::Idle {
            return;
        }
        self.cli_action = super::CliActionState::Uninstalling;
        self.spawn_thread(
            move || {
                let Some(link_path) = uninstall_cli_symlink(Path::new(MACOS_CLI_LINK_PATH))? else {
                    return Ok(None);
                };
                let skill_res = skill_target_dir(SkillTarget::Agents).and_then(|dir| {
                    uninstall_skill(&dir)?;
                    Ok(dir)
                });
                Ok::<_, TekmorError>(Some((link_path, skill_res)))
            },
            |w, result, cx| {
                w.cli_action = super::CliActionState::Idle;
                match result {
                    Ok(Some((cli_path, Ok(skill_dir)))) => {
                        w.set_banner(
                            theme::CalloutKind::Success,
                            l10n::tr_args(
                                "settings.cli.uninstalledNotice",
                                &[
                                    &cli_path.display().to_string(),
                                    &skill_dir.display().to_string(),
                                ],
                            ),
                        );
                    }
                    Ok(Some((cli_path, Err(skill_err)))) => {
                        w.set_banner(
                            theme::CalloutKind::Danger,
                            l10n::tr_args(
                                "settings.cli.skillUninstallFailed",
                                &[&cli_path.display().to_string(), &skill_err.to_string()],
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
}
