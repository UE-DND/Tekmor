use crate::args::{
    DeviceKind, DevicesAction, EnvFormat, FlashAction, GlobalArgs, ProjectAction, ProjectBuildArgs,
    SkillAction, SkillFile, TargetArgs, ToolsAction,
};
use crate::output::{
    CommandFailure, DiagnosticJson, OutputMode, chip_json, connection_json, dfu_json, emit_event,
    flash_progress_json, option_bytes_json, probe_json, serial_device_json, stage_name,
    tool_status_json,
};
use crate::target::{identify_and_confirm, resolve_flash_connection};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tekmor_core::cli_support::{
    SKILL_CONTRACT_MD, SKILL_MD, cli_executable_path, install_skill, skill_target_dir,
};
use tekmor_core::cmake_build::CMakeBuild;
use tekmor_core::command_runner::{CancelToken, CommandRunner, ToolLog};
use tekmor_core::cube_cli::{ChipConnection, ChipInformation, CubeCLI, CubeProgrammer};
use tekmor_core::cube_installation::CubeInstallation;
use tekmor_core::error::{ErrorCode, FlashProgress, Result, TekmorError};
use tekmor_core::firmware_image::FirmwareImage;
use tekmor_core::hardware::DeviceDiscovery;
use tekmor_core::l10n;
use tekmor_core::project::{CMakeSettings, FlashMethod, FlashOptions, ProjectConfiguration};
use tekmor_core::stm32_workflow::{
    STM32Workflow, WorkflowAction, WorkflowContext, WorkflowEvent, WorkflowInteraction,
    WorkflowOutcome,
};
use tekmor_workbench::BuildDiagnosticLocation;

pub type CmdResult = std::result::Result<(&'static str, Value), CommandFailure>;

fn with_cmd<T>(
    command: &'static str,
    result: std::result::Result<T, impl Into<CommandFailure>>,
) -> std::result::Result<T, CommandFailure> {
    result.map_err(|err| err.into().with_command(command))
}

fn installation(global: &GlobalArgs) -> CubeInstallation {
    let dir = global
        .toolchain_dir
        .clone()
        .unwrap_or_else(CubeInstallation::default_directory);
    CubeInstallation::new(dir)
}

fn builder(global: &GlobalArgs) -> CMakeBuild {
    let dir = global
        .cache_dir
        .clone()
        .unwrap_or_else(CMakeBuild::default_cache);
    CMakeBuild::new(dir)
}

pub fn version(global: &GlobalArgs, mode: OutputMode) -> CmdResult {
    let exe = cli_executable_path().map_or_default(|p| p.display().to_string());
    let inst = installation(global);
    let cube_installed = with_cmd("version", inst.cli())?.is_some();
    let ver = env!("CARGO_PKG_VERSION");
    if mode == OutputMode::Human {
        println!("Tekmor {ver} – {exe}");
    }
    Ok((
        "version",
        json!({
            "version": ver,
            "executable": exe,
            "toolchainDir": inst.directory.display().to_string(),
            "cubeInstalled": cube_installed,
        }),
    ))
}

pub fn devices(action: DevicesAction, mode: OutputMode) -> CmdResult {
    let DevicesAction::List { kind } = action;
    let serial = if matches!(kind, DeviceKind::All | DeviceKind::Serial) {
        with_cmd("devices.list", DeviceDiscovery::serial())?
    } else {
        Vec::new()
    };
    let probes = if matches!(kind, DeviceKind::All | DeviceKind::Swd) {
        with_cmd("devices.list", DeviceDiscovery::probes())?
    } else {
        Vec::new()
    };
    let dfu = if matches!(kind, DeviceKind::All | DeviceKind::Dfu) {
        with_cmd("devices.list", DeviceDiscovery::dfu_devices())?
    } else {
        Vec::new()
    };

    if mode == OutputMode::Human {
        for p in &probes {
            println!(
                "swd\t{}\t{}",
                p.serial_number.as_deref().unwrap_or("-"),
                p.label
            );
        }
        for d in &dfu {
            println!(
                "dfu\t{}\t{}",
                d.serial_number.as_deref().unwrap_or("-"),
                d.label
            );
        }
        for s in &serial {
            println!("serial\t{}\t{}", s.id, s.label);
        }
    }

    Ok((
        "devices.list",
        json!({
            "swd": probes.iter().map(probe_json).collect::<Vec<_>>(),
            "dfu": dfu.iter().map(dfu_json).collect::<Vec<_>>(),
            "serial": serial.iter().map(serial_device_json).collect::<Vec<_>>(),
        }),
    ))
}

pub fn tools(
    action: ToolsAction,
    global: &GlobalArgs,
    mode: OutputMode,
    cancel: &CancelToken,
) -> CmdResult {
    let inst = installation(global);
    match action {
        ToolsAction::Status => {
            let cli = with_cmd("tools.status", inst.cli())?;
            let Some(cli) = cli else {
                if mode == OutputMode::Human {
                    println!("CubeCLI: missing ({})", inst.directory.display());
                }
                return Ok((
                    "tools.status",
                    json!({
                        "toolchainDir": inst.directory.display().to_string(),
                        "cubeInstalled": false,
                        "status": Value::Null,
                    }),
                ));
            };
            let status = with_cmd("tools.status", cli.tool_status(cancel))?;
            if mode == OutputMode::Human {
                println!(
                    "toolchainDir: {}\nbuildReady: {}\nprogrammerReady: {}",
                    inst.directory.display(),
                    status.build_issue.is_none(),
                    status.programmer_issue.is_none(),
                );
                if let Some(ref issue) = status.build_issue {
                    println!("buildIssue: {issue}");
                }
                if let Some(ref issue) = status.programmer_issue {
                    println!("programmerIssue: {issue}");
                }
            }
            Ok((
                "tools.status",
                json!({
                    "toolchainDir": inst.directory.display().to_string(),
                    "cubeInstalled": true,
                    "status": tool_status_json(&status),
                }),
            ))
        }
        ToolsAction::Install => {
            let logs = StreamLogs::new(mode, global.quiet, None);
            with_cmd(
                "tools.install",
                inst.prepare_all_tools(cancel, logs.stderr()),
            )?;
            let cli = with_cmd("tools.install", inst_cube(global))?;
            let status = with_cmd("tools.install", cli.tool_status(cancel))?;
            if mode == OutputMode::Human && !global.quiet {
                println!(
                    "{}",
                    l10n::tr_args("cli.toolsReady", &[&inst.directory.display().to_string()])
                );
            }
            Ok((
                "tools.install",
                json!({
                    "toolchainDir": inst.directory.display().to_string(),
                    "status": tool_status_json(&status),
                }),
            ))
        }
        ToolsAction::Env { format } => {
            let cli = with_cmd("tools.env", inst_cube(global))?;
            let inherited: HashMap<String, String> = std::env::vars().collect();
            let logs = StreamLogs::new(mode, true, None);
            let additions = with_cmd(
                "tools.env",
                cli.terminal_environment(&inherited, cancel, logs.stderr()),
            )?;
            match format {
                EnvFormat::Json if mode == OutputMode::Human => {
                    let text = serde_json::to_string_pretty(&additions).map_err(|e| {
                        CommandFailure::from_error(TekmorError::Io(e.to_string()))
                            .with_command("tools.env")
                    })?;
                    println!("{text}");
                }
                EnvFormat::Shell if mode == OutputMode::Human => {
                    for (k, v) in sorted_entries(&additions) {
                        println!("export {k}='{}'", v.replace('\'', "'\\''"));
                    }
                }
                EnvFormat::Powershell if mode == OutputMode::Human => {
                    for (k, v) in sorted_entries(&additions) {
                        println!("$env:{k} = '{}'", v.replace('\'', "''"));
                    }
                }
                EnvFormat::Json | EnvFormat::Shell | EnvFormat::Powershell => {}
            }
            Ok(("tools.env", json!({ "env": additions })))
        }
    }
}

pub fn project(
    action: ProjectAction,
    global: &GlobalArgs,
    mode: OutputMode,
    cancel: &CancelToken,
) -> CmdResult {
    match action {
        ProjectAction::Presets { project } => {
            let dir = with_cmd("project.presets", resolve_project_dir(project.as_deref()))?;
            let presets = with_cmd("project.presets", CMakeBuild::project_presets(&dir))?;
            if mode == OutputMode::Human {
                for p in &presets {
                    println!("{p}");
                }
            }
            Ok((
                "project.presets",
                json!({
                    "project": dir.display().to_string(),
                    "presets": presets,
                }),
            ))
        }
        ProjectAction::Inspect { build } => {
            let cmd = "project.inspect";
            let dir = with_cmd(cmd, resolve_project_dir(build.project.as_deref()))?;
            let cli = with_cmd(cmd, inst_cube(global))?;
            let cfg = with_cmd(
                cmd,
                build_project_config(&build, None, &TargetArgs::default()),
            )?;
            let ctx = WorkflowContext {
                project: Some(dir.clone()),
                configuration: cfg,
                cube: Some(cli.clone()),
                confirmed_target: None,
                target_connection: None,
                configure_fresh: false,
            };
            let (result, snap) = run_workflow(
                global,
                &cli,
                None,
                WorkflowAction::Inspect,
                &ctx,
                mode,
                global.quiet,
                cancel,
                true,
            );
            with_cmd(cmd, result)?;
            if mode == OutputMode::Human {
                println!("presets: {}", snap.presets.join(", "));
                println!("targets: {}", snap.targets.join(", "));
            }
            Ok((
                cmd,
                json!({
                    "project": dir.display().to_string(),
                    "presets": snap.presets,
                    "selectedPreset": snap.selected_preset,
                    "targets": snap.targets,
                    "selectedTarget": snap.selected_target,
                }),
            ))
        }
        ProjectAction::Configure { build, fresh } => {
            let cmd = "project.configure";
            let dir = with_cmd(cmd, resolve_project_dir(build.project.as_deref()))?;
            let cli = with_cmd(cmd, inst_cube(global))?;
            let cfg = with_cmd(
                cmd,
                build_project_config(&build, None, &TargetArgs::default()),
            )?;
            let action = if fresh {
                WorkflowAction::Reconfigure
            } else {
                WorkflowAction::Inspect
            };
            let ctx = WorkflowContext {
                project: Some(dir.clone()),
                configuration: cfg,
                cube: Some(cli.clone()),
                confirmed_target: None,
                target_connection: None,
                configure_fresh: fresh,
            };
            let (result, snap) = run_workflow(
                global,
                &cli,
                None,
                action,
                &ctx,
                mode,
                global.quiet,
                cancel,
                true,
            );
            if let Err(err) = result {
                return Err(CommandFailure::from_error(err)
                    .with_command(cmd)
                    .with_data(json!({
                        "project": dir.display().to_string(),
                        "diagnostics": snap.diagnostics,
                    })));
            }
            if mode == OutputMode::Human && !global.quiet {
                println!(
                    "{}",
                    l10n::tr_args("cli.configured", &[&dir.display().to_string()])
                );
            }
            Ok((
                cmd,
                json!({
                    "project": dir.display().to_string(),
                    "presets": snap.presets,
                    "selectedPreset": snap.selected_preset,
                    "targets": snap.targets,
                    "selectedTarget": snap.selected_target,
                    "diagnostics": snap.diagnostics,
                }),
            ))
        }
        ProjectAction::Build {
            build,
            target,
            fresh,
        } => {
            let cmd = "project.build";
            let dir = with_cmd(cmd, resolve_project_dir(build.project.as_deref()))?;
            let cli = with_cmd(cmd, inst_cube(global))?;
            let cfg = with_cmd(
                cmd,
                build_project_config(&build, target, &TargetArgs::default()),
            )?;
            let (result, snap) = run_project_build(global, &dir, &cfg, &cli, fresh, mode, cancel);
            match result {
                Ok(WorkflowOutcome::Built(path)) => {
                    if mode == OutputMode::Human && !global.quiet {
                        println!("{}", path.display());
                    }
                    Ok((
                        cmd,
                        json!({
                            "project": dir.display().to_string(),
                            "target": snap.selected_target,
                            "artifact": path.display().to_string(),
                            "diagnostics": snap.diagnostics,
                        }),
                    ))
                }
                Ok(WorkflowOutcome::AwaitingTarget) => Err(CommandFailure::from_error(
                    TekmorError::coded(ErrorCode::InvalidConfig, "cli.noTarget"),
                )
                .with_command(cmd)
                .with_data(json!({
                    "targets": snap.targets,
                    "diagnostics": snap.diagnostics,
                }))),
                Ok(_) => Ok((cmd, json!({ "diagnostics": snap.diagnostics }))),
                Err(err) => {
                    Err(CommandFailure::from_error(err)
                        .with_command(cmd)
                        .with_data(json!({
                            "project": dir.display().to_string(),
                            "diagnostics": snap.diagnostics,
                        })))
                }
            }
        }
        ProjectAction::Run {
            build,
            target,
            fresh,
            hw,
            confirm,
        } => {
            let cmd = "project.run";
            let dir = with_cmd(cmd, resolve_project_dir(build.project.as_deref()))?;
            let cli = with_cmd(cmd, inst_cube(global))?;
            let mut cfg = with_cmd(cmd, build_project_config(&build, target, &hw))?;
            with_cmd(cmd, ensure_tools(&cli, true, true, cancel))?;

            // Build first so missing `--target` or compile failures return diagnostics without
            // touching hardware or prompting for confirmation.
            let (build_result, build_snap) =
                run_project_build(global, &dir, &cfg, &cli, fresh, mode, cancel);
            let elf = match build_result {
                Ok(WorkflowOutcome::Built(path)) => path,
                Ok(WorkflowOutcome::AwaitingTarget) => {
                    return Err(CommandFailure::from_error(TekmorError::coded(
                        ErrorCode::InvalidConfig,
                        "cli.noTarget",
                    ))
                    .with_command(cmd)
                    .with_data(json!({
                        "targets": build_snap.targets,
                        "diagnostics": build_snap.diagnostics,
                    })));
                }
                Ok(_) => {
                    return Ok((cmd, json!({ "diagnostics": build_snap.diagnostics })));
                }
                Err(err) => {
                    return Err(CommandFailure::from_error(err).with_command(cmd).with_data(
                        json!({
                            "project": dir.display().to_string(),
                            "diagnostics": build_snap.diagnostics,
                        }),
                    ));
                }
            };

            let (connection, method) = with_cmd(cmd, resolve_flash_connection(&hw))?;
            cfg.flash = method;
            with_cmd(cmd, cfg.validate())?;
            let image = with_cmd(cmd, FirmwareImage::from_file(&elf, None))?;
            let identify_logs = StreamLogs::new(mode, true, None);
            let confirmed = with_cmd(
                cmd,
                identify_and_confirm(
                    &cli,
                    &connection,
                    &cfg.flash_options,
                    &confirm,
                    &l10n::tr("cli.opFlash"),
                    mode,
                    cancel,
                    identify_logs.stderr(),
                ),
            )?;

            let state = Arc::new(Mutex::new(WorkflowCapture::default()));
            let interaction = CliInteraction {
                cli: cli.clone(),
                mode,
                connection: Some(connection.clone()),
                state: state.clone(),
            };
            let ctx = WorkflowContext {
                project: Some(dir.clone()),
                configuration: cfg,
                cube: Some(cli),
                confirmed_target: Some(confirmed.clone()),
                target_connection: Some(connection.clone()),
                configure_fresh: false,
            };
            let logs = StreamLogs::new(mode, global.quiet, Some(state.clone()));
            let flash_result = STM32Workflow::new().execute_flash_image(
                &elf,
                &image,
                false,
                &ctx,
                &interaction,
                cancel,
                logs.stderr(),
            );
            logs.flush();
            let flash_snap = state.lock().unwrap_or_else(PoisonError::into_inner).clone();
            with_cmd(cmd, flash_result).map_err(|failure| {
                if failure.partial_data.is_some() {
                    failure
                } else {
                    failure.with_data(json!({
                        "project": dir.display().to_string(),
                        "target": build_snap.selected_target,
                        "artifact": elf.display().to_string(),
                        "diagnostics": build_snap.diagnostics,
                    }))
                }
            })?;
            if mode == OutputMode::Human && !global.quiet {
                println!("Flashed {} to {}", elf.display(), confirmed.chip.id_label());
            }
            Ok((
                cmd,
                json!({
                    "project": dir.display().to_string(),
                    "target": build_snap.selected_target,
                    "artifact": elf.display().to_string(),
                    "connection": connection_json(&connection),
                    "chip": chip_json(&confirmed.chip),
                    "flashProgress": flash_snap.progress.map(flash_progress_json),
                    "applicationStarted": flash_snap.application_started,
                    "diagnostics": build_snap.diagnostics,
                }),
            ))
        }
    }
}

pub fn flash(
    action: FlashAction,
    global: &GlobalArgs,
    mode: OutputMode,
    cancel: &CancelToken,
) -> CmdResult {
    match action {
        FlashAction::Identify { hw } => {
            let cmd = "flash.identify";
            let cli = with_cmd(cmd, inst_cube(global))?;
            with_cmd(cmd, ensure_tools(&cli, false, true, cancel))?;
            let (connection, _) = with_cmd(cmd, resolve_flash_connection(&hw))?;
            let options = with_cmd(cmd, flash_options(&hw))?;
            let logs = StreamLogs::new(mode, global.quiet, None);
            let chip = with_cmd(
                cmd,
                CubeProgrammer::new(cli).identify_target(
                    &connection,
                    &options,
                    cancel,
                    logs.stderr(),
                ),
            )?;
            if mode == OutputMode::Human {
                println!("{} ({})", chip.title(), chip.details());
            }
            Ok((
                cmd,
                json!({
                    "connection": connection_json(&connection),
                    "chip": chip_json(&chip),
                }),
            ))
        }
        FlashAction::Write {
            file,
            addr,
            hw,
            confirm,
        } => {
            let cmd = "flash.write";
            let options = with_cmd(cmd, flash_options(&hw))?;
            // Validate firmware file and required BIN load address once before touching tools/hardware.
            let image = with_cmd(cmd, FirmwareImage::from_file(&file, addr))?;
            let cli = with_cmd(cmd, inst_cube(global))?;
            with_cmd(cmd, ensure_tools(&cli, false, true, cancel))?;
            let (connection, method) = with_cmd(cmd, resolve_flash_connection(&hw))?;
            let cfg = ProjectConfiguration {
                flash: method,
                flash_options: options,
                ..Default::default()
            };
            with_cmd(cmd, cfg.validate())?;
            let identify_logs = StreamLogs::new(mode, true, None);
            let confirmed = with_cmd(
                cmd,
                identify_and_confirm(
                    &cli,
                    &connection,
                    &cfg.flash_options,
                    &confirm,
                    &l10n::tr("cli.opFlash"),
                    mode,
                    cancel,
                    identify_logs.stderr(),
                ),
            )?;
            let state = Arc::new(Mutex::new(WorkflowCapture::default()));
            let interaction = CliInteraction {
                cli: cli.clone(),
                mode,
                connection: Some(connection.clone()),
                state: state.clone(),
            };
            let ctx = WorkflowContext {
                project: None,
                configuration: cfg,
                cube: Some(cli),
                confirmed_target: Some(confirmed.clone()),
                target_connection: Some(connection.clone()),
                configure_fresh: false,
            };
            let logs = StreamLogs::new(mode, global.quiet, Some(state.clone()));
            with_cmd(
                cmd,
                STM32Workflow::new().execute_flash_image(
                    &file,
                    &image,
                    true,
                    &ctx,
                    &interaction,
                    cancel,
                    logs.stderr(),
                ),
            )?;
            let snap = state.lock().unwrap_or_else(PoisonError::into_inner).clone();
            if mode == OutputMode::Human && !global.quiet {
                println!(
                    "Flashed {} to {}",
                    file.display(),
                    confirmed.chip.id_label()
                );
            }
            Ok((
                cmd,
                json!({
                    "file": file.display().to_string(),
                    "connection": connection_json(&connection),
                    "chip": chip_json(&confirmed.chip),
                    "flashProgress": snap.progress.map(flash_progress_json),
                    "applicationStarted": snap.application_started,
                }),
            ))
        }
        FlashAction::Reset { hw } => {
            let cmd = "flash.reset";
            let cli = with_cmd(cmd, inst_cube(global))?;
            with_cmd(cmd, ensure_tools(&cli, false, true, cancel))?;
            let (connection, method) = with_cmd(cmd, resolve_flash_connection(&hw))?;
            let cfg = ProjectConfiguration {
                flash: method,
                flash_options: with_cmd(cmd, flash_options(&hw))?,
                ..Default::default()
            };
            let ctx = WorkflowContext {
                project: None,
                configuration: cfg,
                cube: Some(cli.clone()),
                confirmed_target: None,
                target_connection: Some(connection.clone()),
                configure_fresh: false,
            };
            let (result, _) = run_workflow(
                global,
                &cli,
                Some(connection.clone()),
                WorkflowAction::ResetTarget,
                &ctx,
                mode,
                global.quiet,
                cancel,
                false,
            );
            with_cmd(cmd, result)?;
            if mode == OutputMode::Human && !global.quiet {
                println!("{}", l10n::tr("cli.targetReset"));
            }
            Ok((cmd, json!({ "connection": connection_json(&connection) })))
        }
        FlashAction::Erase { hw, confirm } => {
            let cmd = "flash.erase";
            let cli = with_cmd(cmd, inst_cube(global))?;
            with_cmd(cmd, ensure_tools(&cli, false, true, cancel))?;
            let (connection, method) = with_cmd(cmd, resolve_flash_connection(&hw))?;
            let cfg = ProjectConfiguration {
                flash: method,
                flash_options: with_cmd(cmd, flash_options(&hw))?,
                ..Default::default()
            };
            let identify_logs = StreamLogs::new(mode, true, None);
            let confirmed = with_cmd(
                cmd,
                identify_and_confirm(
                    &cli,
                    &connection,
                    &cfg.flash_options,
                    &confirm,
                    &l10n::tr("cli.opErase"),
                    mode,
                    cancel,
                    identify_logs.stderr(),
                ),
            )?;
            let ctx = WorkflowContext {
                project: None,
                configuration: cfg,
                cube: Some(cli.clone()),
                confirmed_target: Some(confirmed.clone()),
                target_connection: Some(connection.clone()),
                configure_fresh: false,
            };
            let (result, _) = run_workflow(
                global,
                &cli,
                Some(connection.clone()),
                WorkflowAction::EraseFlash,
                &ctx,
                mode,
                global.quiet,
                cancel,
                false,
            );
            with_cmd(cmd, result)?;
            if mode == OutputMode::Human && !global.quiet {
                println!(
                    "{}",
                    l10n::tr_args("cli.flashErased", &[&confirmed.chip.id_label()])
                );
            }
            Ok((
                cmd,
                json!({
                    "connection": connection_json(&connection),
                    "chip": chip_json(&confirmed.chip),
                }),
            ))
        }
        FlashAction::Dump { output, hw } => {
            let cmd = "flash.dump";
            let cli = with_cmd(cmd, inst_cube(global))?;
            with_cmd(cmd, ensure_tools(&cli, false, true, cancel))?;
            let (connection, method) = with_cmd(cmd, resolve_flash_connection(&hw))?;
            let cfg = ProjectConfiguration {
                flash: method,
                flash_options: with_cmd(cmd, flash_options(&hw))?,
                ..Default::default()
            };
            let ctx = WorkflowContext {
                project: None,
                configuration: cfg,
                cube: Some(cli.clone()),
                confirmed_target: None,
                target_connection: Some(connection.clone()),
                configure_fresh: false,
            };
            let (result, _) = run_workflow(
                global,
                &cli,
                Some(connection.clone()),
                WorkflowAction::DumpFlash(output),
                &ctx,
                mode,
                global.quiet,
                cancel,
                false,
            );
            let outcome = with_cmd(cmd, result)?;
            match outcome {
                WorkflowOutcome::FlashDumped { path, bytes } => {
                    if mode == OutputMode::Human && !global.quiet {
                        println!(
                            "{}",
                            l10n::tr_args(
                                "cli.flashDumped",
                                &[&bytes.to_string(), &path.display().to_string()],
                            )
                        );
                    }
                    Ok((
                        cmd,
                        json!({
                            "connection": connection_json(&connection),
                            "path": path.display().to_string(),
                            "bytes": bytes,
                        }),
                    ))
                }
                _ => Ok((cmd, Value::Null)),
            }
        }
        FlashAction::OptionBytes { hw } => {
            let cmd = "flash.optionBytes";
            let cli = with_cmd(cmd, inst_cube(global))?;
            with_cmd(cmd, ensure_tools(&cli, false, true, cancel))?;
            let (connection, _) = with_cmd(cmd, resolve_flash_connection(&hw))?;
            let options = with_cmd(cmd, flash_options(&hw))?;
            let logs = StreamLogs::new(mode, global.quiet, None);
            let info = with_cmd(
                cmd,
                CubeProgrammer::new(cli).read_option_bytes(
                    &connection,
                    &options,
                    cancel,
                    logs.stderr(),
                ),
            )?;
            if mode == OutputMode::Human {
                print!("{}", info.raw_output);
            }
            Ok((
                cmd,
                json!({
                    "connection": connection_json(&connection),
                    "optionBytes": option_bytes_json(&info),
                }),
            ))
        }
    }
}

pub fn cube(
    args: &[String],
    global: &GlobalArgs,
    mode: OutputMode,
    cancel: &CancelToken,
) -> CmdResult {
    let cmd = "cube";
    let cli = with_cmd(cmd, inst_cube(global))?;
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let timeout = global.timeout.map(Duration::from_secs);
    let logs = StreamLogs::new(mode, global.quiet, None);
    let result = with_cmd(
        cmd,
        cli.run_split(
            &arg_refs,
            None,
            timeout,
            cancel,
            logs.stdout(),
            logs.stderr(),
        ),
    )?;
    let data = json!({
        "exitCode": result.status,
        "stdout": result.output,
        "stderr": result.error_output,
    });
    if result.succeeded() {
        Ok((cmd, data))
    } else {
        Err(CommandFailure::from_error(TekmorError::coded_args(
            ErrorCode::ToolFailed,
            "core.command.failedNoDetail",
            &[cmd, &result.status.to_string()],
        ))
        .with_command(cmd)
        .with_data(data)
        .with_exit(if result.status > 0 { result.status } else { 1 }))
    }
}

pub fn exec(
    args: &[String],
    global: &GlobalArgs,
    mode: OutputMode,
    cancel: &CancelToken,
) -> CmdResult {
    let cmd = "exec";
    let Some((program, rest)) = args.split_first() else {
        return Err(CommandFailure::from_error(TekmorError::coded(
            ErrorCode::InvalidArgs,
            "cli.missingExecProgram",
        ))
        .with_command(cmd));
    };
    let cli = with_cmd(cmd, inst_cube(global))?;
    let inherited: HashMap<String, String> = std::env::vars().collect();
    let env_logs = StreamLogs::new(mode, true, None);
    let mut env = inherited.clone();
    env.extend(with_cmd(
        cmd,
        cli.terminal_environment(&inherited, cancel, env_logs.stderr()),
    )?);
    let arg_refs: Vec<&str> = rest.iter().map(String::as_str).collect();
    let timeout = global.timeout.map(Duration::from_secs);
    let logs = StreamLogs::new(mode, global.quiet, None);
    let result = with_cmd(
        cmd,
        CommandRunner::new().run_split(
            Path::new(program),
            &arg_refs,
            None,
            Some(&env),
            timeout,
            cancel,
            logs.stdout(),
            logs.stderr(),
        ),
    )?;
    let data = json!({
        "program": program,
        "exitCode": result.status,
        "stdout": result.output,
        "stderr": result.error_output,
    });
    if result.succeeded() {
        Ok((cmd, data))
    } else {
        Err(CommandFailure::from_error(TekmorError::coded_args(
            ErrorCode::ToolFailed,
            "core.command.failedNoDetail",
            &[program, &result.status.to_string()],
        ))
        .with_command(cmd)
        .with_data(data)
        .with_exit(if result.status > 0 { result.status } else { 1 }))
    }
}

pub fn skill(action: SkillAction, mode: OutputMode) -> CmdResult {
    match action {
        SkillAction::Path { target } => {
            let dir = with_cmd("skill.path", skill_target_dir(target.to_core()))?;
            if mode == OutputMode::Human {
                println!("{}", dir.display());
            }
            Ok(("skill.path", json!({ "path": dir.display().to_string() })))
        }
        SkillAction::Print { file } => {
            let content = match file {
                SkillFile::Skill => SKILL_MD,
                SkillFile::Contract => SKILL_CONTRACT_MD,
            };
            if mode == OutputMode::Human {
                print!("{content}");
            }
            Ok((
                "skill.print",
                json!({
                    "file": match file {
                        SkillFile::Skill => "SKILL.md",
                        SkillFile::Contract => "references/cli-contract.md",
                    },
                    "content": content,
                }),
            ))
        }
        SkillAction::Install { target, dir, force } => {
            let dest = match dir {
                Some(path) => path,
                None => with_cmd("skill.install", skill_target_dir(target.to_core()))?,
            };
            let files = with_cmd("skill.install", install_skill(&dest, force))?;
            if mode == OutputMode::Human {
                println!(
                    "{}",
                    l10n::tr_args("cli.skillInstalled", &[&dest.display().to_string()])
                );
            }
            Ok((
                "skill.install",
                json!({
                    "dir": dest.display().to_string(),
                    "files": files.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
                }),
            ))
        }
    }
}

#[expect(clippy::too_many_arguments)]
fn run_workflow(
    global: &GlobalArgs,
    cli: &CubeCLI,
    connection: Option<ChipConnection>,
    action: WorkflowAction,
    ctx: &WorkflowContext,
    mode: OutputMode,
    quiet: bool,
    cancel: &CancelToken,
    capture_diagnostics: bool,
) -> (Result<WorkflowOutcome>, WorkflowCapture) {
    let state = Arc::new(Mutex::new(WorkflowCapture::default()));
    let interaction = CliInteraction {
        cli: cli.clone(),
        mode,
        connection,
        state: state.clone(),
    };
    let logs = StreamLogs::new(mode, quiet, capture_diagnostics.then(|| state.clone()));
    let workflow = if capture_diagnostics {
        STM32Workflow::with_builder(builder(global), Box::new(CubeProgrammer::new))
    } else {
        STM32Workflow::new()
    };
    let result = workflow.execute(action, ctx, &interaction, cancel, logs.stderr());
    logs.flush();
    let snap = state.lock().unwrap_or_else(PoisonError::into_inner).clone();
    (result, snap)
}

fn run_project_build(
    global: &GlobalArgs,
    dir: &Path,
    cfg: &ProjectConfiguration,
    cli: &CubeCLI,
    fresh: bool,
    mode: OutputMode,
    cancel: &CancelToken,
) -> (Result<WorkflowOutcome>, WorkflowCapture) {
    let ctx = WorkflowContext {
        project: Some(dir.to_path_buf()),
        configuration: cfg.clone(),
        cube: Some(cli.clone()),
        confirmed_target: None,
        target_connection: None,
        configure_fresh: fresh,
    };
    run_workflow(
        global,
        cli,
        None,
        WorkflowAction::Build,
        &ctx,
        mode,
        global.quiet,
        cancel,
        true,
    )
}

fn inst_cube(global: &GlobalArgs) -> Result<CubeCLI> {
    installation(global)
        .cli()?
        .ok_or_else(|| TekmorError::coded(ErrorCode::ToolMissing, "core.workflow.requireCube"))
}

fn resolve_project_dir(explicit: Option<&Path>) -> Result<PathBuf> {
    let path = match explicit {
        Some(p) => p.to_path_buf(),
        None => std::env::current_dir()?,
    };
    Ok(dunce::canonicalize(path)?)
}

fn flash_options(hw: &TargetArgs) -> Result<FlashOptions> {
    if let Some(freq) = hw.swd_freq_khz
        && !FlashOptions::SWD_FREQUENCIES_KHZ.contains(&freq)
    {
        return Err(TekmorError::coded_args(
            ErrorCode::InvalidArgs,
            "cli.invalidSwdFreq",
            &[&freq.to_string()],
        ));
    }
    let opts = FlashOptions {
        swd_mode: hw.swd_mode.to_core(),
        swd_frequency_khz: hw.swd_freq_khz,
        uart_baud_rate: hw.uart_baud,
    };
    opts.validate()?;
    Ok(opts)
}

fn build_project_config(
    build: &ProjectBuildArgs,
    target: Option<String>,
    hw: &TargetArgs,
) -> Result<ProjectConfiguration> {
    let cfg = ProjectConfiguration {
        cmake: CMakeSettings {
            configure_preset: build.preset.clone(),
            target,
            toolchain_file: build.toolchain_file.clone(),
            build_type: build.build_type.to_cmake(),
        },
        flash: hw
            .method
            .map_or_else(FlashMethod::default, crate::args::FlashMethodArg::to_core),
        flash_options: flash_options(hw)?,
        ..Default::default()
    };
    cfg.validate()?;
    Ok(cfg)
}

fn ensure_tools(cli: &CubeCLI, build: bool, programmer: bool, cancel: &CancelToken) -> Result<()> {
    let status = cli.tool_status(cancel)?;
    if build && let Some(issue) = status.build_issue {
        return Err(TekmorError::coded_msg(
            ErrorCode::ToolMissing,
            format!("{issue} {}", l10n::tr("cli.toolsMissingBuild")),
        ));
    }
    if programmer && let Some(issue) = status.programmer_issue {
        return Err(TekmorError::coded_msg(
            ErrorCode::ToolMissing,
            format!("{issue} {}", l10n::tr("cli.toolsMissingProgrammer")),
        ));
    }
    Ok(())
}

#[derive(Clone, Default)]
struct WorkflowCapture {
    presets: Vec<String>,
    selected_preset: Option<String>,
    targets: Vec<String>,
    selected_target: Option<String>,
    progress: Option<FlashProgress>,
    application_started: bool,
    diagnostics: Vec<DiagnosticJson>,
}

struct CliInteraction {
    cli: CubeCLI,
    mode: OutputMode,
    connection: Option<ChipConnection>,
    state: Arc<Mutex<WorkflowCapture>>,
}

impl WorkflowInteraction for CliInteraction {
    fn select_flash_connection(&self, _method: FlashMethod) -> Result<(ChipConnection, usize)> {
        self.connection.clone().map_or_else(
            || {
                Err(TekmorError::coded_args(
                    ErrorCode::DeviceNotFound,
                    "cli.deviceNotFound",
                    &[&l10n::tr("cli.kind.target")],
                ))
            },
            |conn| Ok((conn, 1)),
        )
    }

    fn check_tools(&self, build: bool, programmer: bool, cancel: &CancelToken) -> Result<()> {
        ensure_tools(&self.cli, build, programmer, cancel)
    }

    fn receive(&self, event: WorkflowEvent) {
        let mut snap = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        match event {
            WorkflowEvent::Stage(stage) => {
                emit_event(self.mode, "stage", json!({ "stage": stage_name(&stage) }));
            }
            WorkflowEvent::Presets { names, selected } => {
                snap.presets.clone_from(&names);
                snap.selected_preset.clone_from(&selected);
                emit_event(
                    self.mode,
                    "presets",
                    json!({ "names": names, "selected": selected }),
                );
            }
            WorkflowEvent::Targets { names, selected } => {
                snap.targets.clone_from(&names);
                snap.selected_target.clone_from(&selected);
                emit_event(
                    self.mode,
                    "targets",
                    json!({ "names": names, "selected": selected }),
                );
            }
            WorkflowEvent::BuiltArtifact { path, usage } => {
                emit_event(
                    self.mode,
                    "artifact",
                    json!({
                        "path": path.display().to_string(),
                        "flashBytes": usage.as_ref().map(|u| u.flash_bytes),
                        "flashCapacity": usage.as_ref().map(|u| u.flash_capacity),
                    }),
                );
            }
            WorkflowEvent::ChipRead(conn, chip) => {
                emit_event(
                    self.mode,
                    "chip",
                    json!({
                        "connection": connection_json(&conn),
                        "chip": chip_json(&chip),
                    }),
                );
            }
            WorkflowEvent::FlashProgress(progress) => {
                snap.progress = Some(progress);
                emit_event(self.mode, "progress", flash_progress_json(progress));
            }
            WorkflowEvent::ApplicationStarted => {
                snap.application_started = true;
            }
            WorkflowEvent::ClearArtifact
            | WorkflowEvent::ToolsReady
            | WorkflowEvent::SelectedImage { .. }
            | WorkflowEvent::FirmwareUsage(_)
            | WorkflowEvent::WriteEnded => {}
        }
    }
}

struct StreamLogs {
    stdout: ToolLog,
    stderr: ToolLog,
    stdout_buf: Arc<Mutex<String>>,
    stderr_buf: Arc<Mutex<String>>,
    mode: OutputMode,
    capture: Option<Arc<Mutex<WorkflowCapture>>>,
}

impl StreamLogs {
    fn new(mode: OutputMode, quiet: bool, capture: Option<Arc<Mutex<WorkflowCapture>>>) -> Self {
        let stdout_buf = Arc::new(Mutex::new(String::new()));
        let stderr_buf = Arc::new(Mutex::new(String::new()));
        let stdout = make_stream_sink(mode, quiet, true, stdout_buf.clone(), capture.clone());
        let stderr = make_stream_sink(mode, quiet, false, stderr_buf.clone(), capture.clone());
        Self {
            stdout,
            stderr,
            stdout_buf,
            stderr_buf,
            mode,
            capture,
        }
    }

    const fn stdout(&self) -> &ToolLog {
        &self.stdout
    }

    const fn stderr(&self) -> &ToolLog {
        &self.stderr
    }

    fn flush(&self) {
        let Some(ref state) = self.capture else {
            return;
        };
        for buf in [&self.stdout_buf, &self.stderr_buf] {
            let tail = std::mem::take(&mut *buf.lock().unwrap_or_else(PoisonError::into_inner));
            if !tail.is_empty() {
                emit_diagnostic_line(self.mode, &tail, state);
            }
        }
    }
}

fn make_stream_sink(
    mode: OutputMode,
    quiet: bool,
    is_stdout: bool,
    line_buf: Arc<Mutex<String>>,
    capture: Option<Arc<Mutex<WorkflowCapture>>>,
) -> ToolLog {
    Arc::new(move |chunk: &str| {
        if mode == OutputMode::Jsonl {
            emit_event(mode, "log", json!({ "text": chunk }));
        } else if mode == OutputMode::Human && (!quiet || is_stdout) {
            if is_stdout {
                let mut out = std::io::stdout().lock();
                let _ = write!(out, "{chunk}");
                let _ = out.flush();
            } else {
                let mut err = std::io::stderr().lock();
                let _ = write!(err, "{chunk}");
                let _ = err.flush();
            }
        }
        if let Some(ref state) = capture {
            let completed_lines = {
                let mut lines = Vec::new();
                let mut pending = line_buf.lock().unwrap_or_else(PoisonError::into_inner);
                pending.push_str(chunk);
                while let Some(pos) = pending.find('\n') {
                    lines.push(pending.drain(..=pos).collect::<String>());
                }
                drop(pending);
                lines
            };
            for raw_line in completed_lines {
                emit_diagnostic_line(mode, &raw_line, state);
            }
        }
    })
}

fn emit_diagnostic_line(mode: OutputMode, raw_line: &str, state: &Arc<Mutex<WorkflowCapture>>) {
    let plain = ChipInformation::plain_text(raw_line);
    if let Some(loc) = BuildDiagnosticLocation::parse(&plain) {
        let diag = DiagnosticJson::from_location(loc, &plain);
        emit_event(
            mode,
            "diagnostic",
            json!({
                "path": diag.path,
                "line": diag.line,
                "column": diag.column,
                "raw": diag.raw,
            }),
        );
        state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .diagnostics
            .push(diag);
    }
}

fn sorted_entries(map: &HashMap<String, String>) -> Vec<(&String, &String)> {
    let mut entries: Vec<_> = map.iter().collect();
    entries.sort_by_key(|(k, _)| *k);
    entries
}
