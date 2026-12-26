use crate::args::{
    DeviceKind, DevicesAction, EnvFormat, FlashAction, GlobalArgs, ProjectAction, ProjectBuildArgs,
    SkillAction, SkillFile, TargetArgs, ToolsAction,
};
use crate::output::{
    CommandFailure, DiagnosticJson, OutputMode, chip_json, connection_json, connection_probe_sn,
    devices_json, emit_event, flash_progress_json, insert_opt, option_bytes_json, stage_name,
    tool_status_json,
};
use crate::serial::PendingSerialMonitor;
use crate::target::{identify_and_confirm, resolve_flash_connection};
use ochetos_core::cli_support::{
    SKILL_CONTRACT_MD, SKILL_MD, cli_executable_path, install_skill, require_bundled_skill,
    skill_target_dir, uninstall_skill, uninstall_skill_if_target,
};
use ochetos_core::cmake_build::CMakeBuild;
use ochetos_core::command_runner::{CancelToken, CommandRunner, ToolLog};
use ochetos_core::cube_cli::{ChipConnection, ChipInformation, CubeCLI, CubeProgrammer};
use ochetos_core::cube_installation::CubeInstallation;
use ochetos_core::error::{ErrorCode, FlashProgress, OchetosError, Result};
use ochetos_core::firmware::FirmwareUsage;
use ochetos_core::firmware_image::FirmwareImage;
use ochetos_core::hardware::DeviceDiscovery;
use ochetos_core::l10n;
use ochetos_core::project::{CMakeSettings, FlashMethod, FlashOptions, ProjectConfiguration};
use ochetos_core::stm32_workflow::{
    STM32Workflow, WorkflowAction, WorkflowContext, WorkflowEvent, WorkflowInteraction,
    WorkflowOutcome,
};
use ochetos_workbench::{AnsiStreamParser, BuildDiagnosticLocation};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

const MAX_DIAGNOSTICS: usize = 25;
const MAX_LOG_TAIL_BYTES: usize = 4096;
const MAX_LOG_TAIL_LINES: usize = 30;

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
    let exe = with_cmd(
        "version",
        cli_executable_path()
            .and_then(|p| p.ok_or_else(|| OchetosError::tr("settings.cli.bundledMissing"))),
    )
    .map(|p| p.display().to_string())?;
    let inst = installation(global);
    let cube_installed = with_cmd("version", inst.cli())?.is_some();
    let ver = env!("CARGO_PKG_VERSION");
    if mode == OutputMode::Human {
        println!("Ochetos {ver} – {exe}");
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

pub fn status(
    project: Option<&Path>,
    kind: DeviceKind,
    verbose: bool,
    global: &GlobalArgs,
    mode: OutputMode,
    cancel: &CancelToken,
) -> CmdResult {
    let cmd = "status";
    let exe = with_cmd(
        cmd,
        cli_executable_path()
            .and_then(|p| p.ok_or_else(|| OchetosError::tr("settings.cli.bundledMissing"))),
    )
    .map(|p| p.display().to_string())?;
    let ver = env!("CARGO_PKG_VERSION");
    let inst = installation(global);
    let cube = with_cmd(cmd, inst.cli())?;
    let tool_status = cube
        .as_ref()
        .map(|cli| with_cmd(cmd, cli.tool_status(cancel)))
        .transpose()?;

    let serial = if matches!(kind, DeviceKind::All | DeviceKind::Serial) {
        with_cmd(cmd, DeviceDiscovery::serial())?
    } else {
        Vec::new()
    };
    let probes = if matches!(kind, DeviceKind::All | DeviceKind::Swd) {
        with_cmd(cmd, DeviceDiscovery::probes())?
    } else {
        Vec::new()
    };
    let dfu = if matches!(kind, DeviceKind::All | DeviceKind::Dfu) {
        with_cmd(cmd, DeviceDiscovery::dfu_devices())?
    } else {
        Vec::new()
    };

    let project_info = if let Some(proj_arg) = project {
        let dir = with_cmd(cmd, resolve_project_dir(Some(proj_arg)))?;
        let presets = with_cmd(cmd, CMakeBuild::project_presets(&dir))?;
        Some((dir, presets))
    } else {
        None
    };

    if mode == OutputMode::Human {
        println!("Ochetos {ver} – {exe}");
        println!("toolchainDir: {}", inst.directory.display());
        if let Some(ref st) = tool_status {
            println!(
                "buildReady: {}\nprogrammerReady: {}",
                st.build_issue.is_none(),
                st.programmer_issue.is_none(),
            );
            if let Some(ref issue) = st.build_issue {
                println!("buildIssue: {issue}");
            }
            if let Some(ref issue) = st.programmer_issue {
                println!("programmerIssue: {issue}");
            }
        } else {
            println!("cubeInstalled: false");
        }
        print_devices_human(&probes, &dfu, &serial);
        if let Some((ref dir, ref presets)) = project_info {
            println!("project: {}", dir.display());
            if !presets.is_empty() {
                println!("presets: {}", presets.join(", "));
            }
        }
    }

    let mut data = serde_json::Map::new();
    data.insert("version".into(), json!(ver));
    if !exe.is_empty() {
        data.insert("executable".into(), json!(exe));
    }
    data.insert(
        "toolchainDir".into(),
        json!(inst.directory.display().to_string()),
    );
    data.insert("cubeInstalled".into(), json!(tool_status.is_some()));
    if let Some(ref st) = tool_status {
        data.insert("tools".into(), tool_status_json(st, verbose));
    }
    let devices = devices_json(&probes, &dfu, &serial);
    if devices.as_object().is_some_and(|o| !o.is_empty()) {
        data.insert("devices".into(), devices);
    }
    if let Some((dir, presets)) = project_info {
        let mut proj = serde_json::Map::new();
        proj.insert("path".into(), json!(dir.display().to_string()));
        if !presets.is_empty() {
            proj.insert("presets".into(), json!(presets));
        }
        data.insert("project".into(), Value::Object(proj));
    }
    Ok((cmd, Value::Object(data)))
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
        print_devices_human(&probes, &dfu, &serial);
    }

    Ok(("devices.list", devices_json(&probes, &dfu, &serial)))
}

fn print_devices_human(
    probes: &[ochetos_core::hardware::STLinkProbe],
    dfu: &[ochetos_core::hardware::DFUDevice],
    serial: &[ochetos_core::hardware::SerialDevice],
) {
    for p in probes {
        println!(
            "swd\t{}\t{}",
            p.serial_number.as_deref().unwrap_or("-"),
            p.label
        );
    }
    for d in dfu {
        println!(
            "dfu\t{}\t{}",
            d.serial_number.as_deref().unwrap_or("-"),
            d.label
        );
    }
    for s in serial {
        println!("serial\t{}\t{}", s.id, s.label);
    }
}

pub fn tools(
    action: ToolsAction,
    global: &GlobalArgs,
    mode: OutputMode,
    cancel: &CancelToken,
) -> CmdResult {
    let inst = installation(global);
    match action {
        ToolsAction::Status { verbose } => {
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
                    "status": tool_status_json(&status, verbose),
                }),
            ))
        }
        ToolsAction::Install { verbose } => {
            let logs = StreamLogs::new(mode, global.quiet, false, None);
            let install_res = inst.prepare_all_tools(cancel, logs.stderr());
            logs.flush();
            with_cmd("tools.install", install_res)
                .map_err(|f| attach_log_tail(f, mode, global.quiet, &logs))?;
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
                    "status": tool_status_json(&status, verbose),
                }),
            ))
        }
        ToolsAction::Env { format } => {
            let cli = with_cmd("tools.env", inst_cube(global))?;
            let inherited: HashMap<String, String> = std::env::vars().collect();
            let logs = StreamLogs::new(mode, true, false, None);
            let additions = with_cmd(
                "tools.env",
                cli.terminal_environment(&inherited, cancel, logs.stderr()),
            )
            .map_err(|f| attach_log_tail(f, mode, true, &logs))?;
            match format {
                EnvFormat::Json if mode == OutputMode::Human => {
                    let text = serde_json::to_string_pretty(&additions).map_err(|e| {
                        CommandFailure::from_error(OchetosError::Io(e.to_string()))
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
            let mut data = serde_json::Map::new();
            data.insert("project".into(), json!(dir.display().to_string()));
            insert_project_selection(&mut data, &snap, mode);
            Ok((cmd, Value::Object(data)))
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
                let mut data = serde_json::Map::new();
                data.insert("project".into(), json!(dir.display().to_string()));
                insert_diagnostics(&mut data, &snap, mode);
                return Err(CommandFailure::from_error(err)
                    .with_command(cmd)
                    .with_data(Value::Object(data)));
            }
            if mode == OutputMode::Human && !global.quiet {
                println!(
                    "{}",
                    l10n::tr_args("cli.configured", &[&dir.display().to_string()])
                );
            }
            let mut data = serde_json::Map::new();
            data.insert("project".into(), json!(dir.display().to_string()));
            insert_project_selection(&mut data, &snap, mode);
            insert_diagnostics(&mut data, &snap, mode);
            Ok((cmd, Value::Object(data)))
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
                    let mut data = serde_json::Map::new();
                    data.insert("project".into(), json!(dir.display().to_string()));
                    insert_opt(
                        &mut data,
                        "target",
                        snap.selected_target.as_ref().map(|t| json!(t)),
                    );
                    data.insert("artifact".into(), json!(path.display().to_string()));
                    insert_diagnostics(&mut data, &snap, mode);
                    Ok((cmd, Value::Object(data)))
                }
                Ok(WorkflowOutcome::AwaitingTarget) => {
                    let mut data = serde_json::Map::new();
                    if mode != OutputMode::Jsonl && !snap.targets.is_empty() {
                        data.insert("targets".into(), json!(snap.targets));
                    }
                    insert_diagnostics(&mut data, &snap, mode);
                    Err(CommandFailure::from_error(OchetosError::coded(
                        ErrorCode::InvalidConfig,
                        "cli.noTarget",
                    ))
                    .with_command(cmd)
                    .with_data(Value::Object(data)))
                }
                Ok(_) => {
                    let mut data = serde_json::Map::new();
                    insert_diagnostics(&mut data, &snap, mode);
                    Ok((cmd, Value::Object(data)))
                }
                Err(err) => {
                    let mut data = serde_json::Map::new();
                    data.insert("project".into(), json!(dir.display().to_string()));
                    insert_diagnostics(&mut data, &snap, mode);
                    Err(CommandFailure::from_error(err)
                        .with_command(cmd)
                        .with_data(Value::Object(data)))
                }
            }
        }
        ProjectAction::Run {
            build,
            target,
            fresh,
            hw,
            confirm,
            monitor,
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
                    let mut data = serde_json::Map::new();
                    if mode != OutputMode::Jsonl && !build_snap.targets.is_empty() {
                        data.insert("targets".into(), json!(build_snap.targets));
                    }
                    insert_diagnostics(&mut data, &build_snap, mode);
                    return Err(CommandFailure::from_error(OchetosError::coded(
                        ErrorCode::InvalidConfig,
                        "cli.noTarget",
                    ))
                    .with_command(cmd)
                    .with_data(Value::Object(data)));
                }
                Ok(_) => {
                    let mut data = serde_json::Map::new();
                    insert_diagnostics(&mut data, &build_snap, mode);
                    return Ok((cmd, Value::Object(data)));
                }
                Err(err) => {
                    let mut data = serde_json::Map::new();
                    data.insert("project".into(), json!(dir.display().to_string()));
                    insert_diagnostics(&mut data, &build_snap, mode);
                    return Err(CommandFailure::from_error(err)
                        .with_command(cmd)
                        .with_data(Value::Object(data)));
                }
            };

            let (connection, method) = with_cmd(cmd, resolve_flash_connection(&hw))?;
            cfg.flash = method;
            with_cmd(cmd, cfg.validate())?;
            let image = with_cmd(cmd, FirmwareImage::from_file(&elf, None))?;
            let pending_monitor = with_cmd(
                cmd,
                PendingSerialMonitor::prepare(&monitor, matches!(method, FlashMethod::Swd)),
            )?;
            let identify_logs = StreamLogs::new(mode, true, false, None);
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
            )
            .map_err(|f| attach_log_tail(f, mode, true, &identify_logs))?;

            let mut initial_state = WorkflowCapture::default();
            if mode == OutputMode::Jsonl {
                initial_state.last_chip = Some((connection.clone(), confirmed.chip.clone()));
            }
            let state = Arc::new(Mutex::new(initial_state));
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
            let logs = StreamLogs::new(mode, global.quiet, false, Some(state.clone()));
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
                let failure = if failure.partial_data.is_some() {
                    failure
                } else {
                    let mut data = serde_json::Map::new();
                    data.insert("project".into(), json!(dir.display().to_string()));
                    insert_opt(
                        &mut data,
                        "target",
                        build_snap.selected_target.as_ref().map(|t| json!(t)),
                    );
                    data.insert("artifact".into(), json!(elf.display().to_string()));
                    insert_diagnostics(&mut data, &build_snap, mode);
                    failure.with_data(Value::Object(data))
                };
                attach_log_tail(failure, mode, global.quiet, &logs)
            })?;
            if mode == OutputMode::Human && !global.quiet {
                println!("Flashed {} to {}", elf.display(), confirmed.chip.id_label());
            }
            let serial_data = if let Some(mon) = pending_monitor {
                Some(with_cmd(cmd, mon.finish(mode, cancel)).map_err(|failure| {
                    let mut data = failure
                        .partial_data
                        .as_deref()
                        .and_then(Value::as_object)
                        .cloned()
                        .unwrap_or_default();
                    data.insert("flashed".into(), json!(true));
                    data.insert("artifact".into(), json!(elf.display().to_string()));
                    failure.with_data(Value::Object(data))
                })?)
            } else {
                None
            };
            let mut data = serde_json::Map::new();
            data.insert("project".into(), json!(dir.display().to_string()));
            insert_opt(
                &mut data,
                "target",
                build_snap.selected_target.as_ref().map(|t| json!(t)),
            );
            data.insert("artifact".into(), json!(elf.display().to_string()));
            insert_flash_summary(&mut data, &connection, &confirmed.chip, &flash_snap, mode);
            insert_diagnostics(&mut data, &build_snap, mode);
            insert_opt(&mut data, "serial", serial_data);
            Ok((cmd, Value::Object(data)))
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
            let options = with_cmd(cmd, flash_options(&hw))?;
            let cli = with_cmd(cmd, inst_cube(global))?;
            with_cmd(cmd, ensure_tools(&cli, false, true, cancel))?;
            let (connection, _) = with_cmd(cmd, resolve_flash_connection(&hw))?;
            let logs = StreamLogs::new(mode, global.quiet, false, None);
            let chip = with_cmd(
                cmd,
                CubeProgrammer::new(cli).identify_target(
                    &connection,
                    &options,
                    cancel,
                    logs.stderr(),
                ),
            )
            .map_err(|f| attach_log_tail(f, mode, global.quiet, &logs))?;
            if mode == OutputMode::Human {
                println!("{} ({})", chip.title(), chip.details());
            }
            Ok((
                cmd,
                json!({
                    "connection": connection_json(&connection),
                    "chip": chip_json(&chip, connection_probe_sn(&connection)),
                }),
            ))
        }
        FlashAction::Write {
            file,
            addr,
            hw,
            confirm,
            monitor,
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
            let pending_monitor = with_cmd(
                cmd,
                PendingSerialMonitor::prepare(&monitor, matches!(method, FlashMethod::Swd)),
            )?;
            let identify_logs = StreamLogs::new(mode, true, false, None);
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
            )
            .map_err(|f| attach_log_tail(f, mode, true, &identify_logs))?;
            let mut initial_state = WorkflowCapture::default();
            if mode == OutputMode::Jsonl {
                initial_state.last_chip = Some((connection.clone(), confirmed.chip.clone()));
            }
            let state = Arc::new(Mutex::new(initial_state));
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
            let logs = StreamLogs::new(mode, global.quiet, false, Some(state.clone()));
            let flash_res = STM32Workflow::new().execute_flash_image(
                &file,
                &image,
                true,
                &ctx,
                &interaction,
                cancel,
                logs.stderr(),
            );
            logs.flush();
            with_cmd(cmd, flash_res).map_err(|f| attach_log_tail(f, mode, global.quiet, &logs))?;
            let snap = state.lock().unwrap_or_else(PoisonError::into_inner).clone();
            if mode == OutputMode::Human && !global.quiet {
                println!(
                    "Flashed {} to {}",
                    file.display(),
                    confirmed.chip.id_label()
                );
            }
            let serial_data = if let Some(mon) = pending_monitor {
                Some(with_cmd(cmd, mon.finish(mode, cancel)).map_err(|failure| {
                    let mut data = failure
                        .partial_data
                        .as_deref()
                        .and_then(Value::as_object)
                        .cloned()
                        .unwrap_or_default();
                    data.insert("flashed".into(), json!(true));
                    data.insert("file".into(), json!(file.display().to_string()));
                    failure.with_data(Value::Object(data))
                })?)
            } else {
                None
            };
            let mut data = serde_json::Map::new();
            data.insert("file".into(), json!(file.display().to_string()));
            insert_flash_summary(&mut data, &connection, &confirmed.chip, &snap, mode);
            insert_opt(&mut data, "serial", serial_data);
            Ok((cmd, Value::Object(data)))
        }
        FlashAction::Reset { hw } => {
            let cmd = "flash.reset";
            let options = with_cmd(cmd, flash_options(&hw))?;
            let cli = with_cmd(cmd, inst_cube(global))?;
            with_cmd(cmd, ensure_tools(&cli, false, true, cancel))?;
            let (connection, method) = with_cmd(cmd, resolve_flash_connection(&hw))?;
            let cfg = ProjectConfiguration {
                flash: method,
                flash_options: options,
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
            let (result, snap) = run_workflow(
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
            with_cmd(cmd, result).map_err(|f| attach_snap_tail(f, &snap))?;
            if mode == OutputMode::Human && !global.quiet {
                println!("{}", l10n::tr("cli.targetReset"));
            }
            Ok((cmd, json!({ "connection": connection_json(&connection) })))
        }
        FlashAction::Erase { hw, confirm } => {
            let cmd = "flash.erase";
            let options = with_cmd(cmd, flash_options(&hw))?;
            let cli = with_cmd(cmd, inst_cube(global))?;
            with_cmd(cmd, ensure_tools(&cli, false, true, cancel))?;
            let (connection, method) = with_cmd(cmd, resolve_flash_connection(&hw))?;
            let cfg = ProjectConfiguration {
                flash: method,
                flash_options: options,
                ..Default::default()
            };
            let identify_logs = StreamLogs::new(mode, true, false, None);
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
            )
            .map_err(|f| attach_log_tail(f, mode, true, &identify_logs))?;
            let ctx = WorkflowContext {
                project: None,
                configuration: cfg,
                cube: Some(cli.clone()),
                confirmed_target: Some(confirmed.clone()),
                target_connection: Some(connection.clone()),
                configure_fresh: false,
            };
            let (result, snap) = run_workflow(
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
            with_cmd(cmd, result).map_err(|f| attach_snap_tail(f, &snap))?;
            if mode == OutputMode::Human && !global.quiet {
                println!(
                    "{}",
                    l10n::tr_args("cli.flashErased", &[&confirmed.chip.id_label()])
                );
            }
            let mut data = serde_json::Map::new();
            data.insert("connection".into(), connection_json(&connection));
            if mode != OutputMode::Jsonl {
                data.insert(
                    "chip".into(),
                    chip_json(&confirmed.chip, connection_probe_sn(&connection)),
                );
            }
            Ok((cmd, Value::Object(data)))
        }
        FlashAction::Dump { output, hw } => {
            let cmd = "flash.dump";
            let options = with_cmd(cmd, flash_options(&hw))?;
            let cli = with_cmd(cmd, inst_cube(global))?;
            with_cmd(cmd, ensure_tools(&cli, false, true, cancel))?;
            let (connection, method) = with_cmd(cmd, resolve_flash_connection(&hw))?;
            let cfg = ProjectConfiguration {
                flash: method,
                flash_options: options,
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
            let (result, snap) = run_workflow(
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
            let outcome = with_cmd(cmd, result).map_err(|f| attach_snap_tail(f, &snap))?;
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
        FlashAction::OptionBytes {
            hw,
            rdp_only,
            verbose,
        } => {
            let cmd = "flash.optionBytes";
            let options = with_cmd(cmd, flash_options(&hw))?;
            let cli = with_cmd(cmd, inst_cube(global))?;
            with_cmd(cmd, ensure_tools(&cli, false, true, cancel))?;
            let (connection, _) = with_cmd(cmd, resolve_flash_connection(&hw))?;
            let logs = StreamLogs::new(mode, global.quiet, false, None);
            let info = with_cmd(
                cmd,
                CubeProgrammer::new(cli).read_option_bytes(
                    &connection,
                    &options,
                    cancel,
                    logs.stderr(),
                ),
            )
            .map_err(|f| attach_log_tail(f, mode, global.quiet, &logs))?;
            if mode == OutputMode::Human {
                print!("{}", info.raw_output);
            }
            Ok((
                cmd,
                json!({
                    "connection": connection_json(&connection),
                    "optionBytes": option_bytes_json(&info, rdp_only, verbose),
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
    let logs = StreamLogs::new(mode, global.quiet, true, None);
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
    let data = passthrough_data(
        None,
        result.status,
        &result.output,
        &result.error_output,
        mode,
        global.quiet,
    );
    if result.succeeded() {
        Ok((cmd, data))
    } else {
        Err(CommandFailure::from_error(OchetosError::coded_args(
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
        return Err(CommandFailure::from_error(OchetosError::coded(
            ErrorCode::InvalidArgs,
            "cli.missingExecProgram",
        ))
        .with_command(cmd));
    };
    let cli = with_cmd(cmd, inst_cube(global))?;
    let inherited: HashMap<String, String> = std::env::vars().collect();
    let env_logs = StreamLogs::new(mode, true, false, None);
    let mut env = inherited.clone();
    env.extend(
        with_cmd(
            cmd,
            cli.terminal_environment(&inherited, cancel, env_logs.stderr()),
        )
        .map_err(|f| attach_log_tail(f, mode, true, &env_logs))?,
    );
    let arg_refs: Vec<&str> = rest.iter().map(String::as_str).collect();
    let timeout = global.timeout.map(Duration::from_secs);
    let logs = StreamLogs::new(mode, global.quiet, true, None);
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
    let data = passthrough_data(
        Some(program),
        result.status,
        &result.output,
        &result.error_output,
        mode,
        global.quiet,
    );
    if result.succeeded() {
        Ok((cmd, data))
    } else {
        Err(CommandFailure::from_error(OchetosError::coded_args(
            ErrorCode::ToolFailed,
            "core.command.failedNoDetail",
            &[program, &result.status.to_string()],
        ))
        .with_command(cmd)
        .with_data(data)
        .with_exit(if result.status > 0 { result.status } else { 1 }))
    }
}

fn passthrough_data(
    program: Option<&str>,
    exit_code: i32,
    stdout: &str,
    stderr: &str,
    mode: OutputMode,
    quiet: bool,
) -> Value {
    let mut data = serde_json::Map::new();
    if let Some(prog) = program {
        data.insert("program".into(), json!(prog));
    }
    data.insert("exitCode".into(), json!(exit_code));
    let include_streams = mode != OutputMode::Jsonl || quiet;
    if include_streams {
        if !stdout.is_empty() {
            data.insert("stdout".into(), json!(stdout));
        }
        if !stderr.is_empty() {
            data.insert("stderr".into(), json!(stderr));
        }
    }
    Value::Object(data)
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
            let source = with_cmd("skill.install", require_bundled_skill())?;
            with_cmd("skill.install", install_skill(&dest, &source, force))?;
            if mode == OutputMode::Human {
                println!(
                    "{}",
                    l10n::tr_args(
                        "cli.skillInstalled",
                        &[&dest.display().to_string(), &source.display().to_string()],
                    )
                );
            }
            Ok((
                "skill.install",
                json!({
                    "link": dest.display().to_string(),
                    "target": source.display().to_string(),
                }),
            ))
        }
        SkillAction::Uninstall {
            target,
            dir,
            if_matches_bundled,
            force,
        } => {
            let dest = match dir {
                Some(path) => path,
                None => with_cmd("skill.uninstall", skill_target_dir(target.to_core()))?,
            };
            let source = with_cmd("skill.uninstall", require_bundled_skill())?;
            let removed = with_cmd(
                "skill.uninstall",
                if if_matches_bundled {
                    uninstall_skill_if_target(&dest, &source)
                } else {
                    uninstall_skill(&dest, &source, force)
                },
            )?;
            if mode == OutputMode::Human {
                let key = if removed {
                    "cli.skillUninstalled"
                } else {
                    "cli.skillNotInstalled"
                };
                println!("{}", l10n::tr_args(key, &[&dest.display().to_string()]));
            }
            Ok((
                "skill.uninstall",
                json!({
                    "link": dest.display().to_string(),
                    "removed": removed,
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
    let logs = StreamLogs::new(
        mode,
        quiet,
        false,
        capture_diagnostics.then(|| state.clone()),
    );
    let workflow = if capture_diagnostics {
        STM32Workflow::with_builder(builder(global), Box::new(CubeProgrammer::new))
    } else {
        STM32Workflow::new()
    };
    let result = workflow.execute(action, ctx, &interaction, cancel, logs.stderr());
    logs.flush();
    let mut snap = state.lock().unwrap_or_else(PoisonError::into_inner).clone();
    if result.is_err()
        && snap.diagnostics.is_empty()
        && (mode == OutputMode::Json || (mode == OutputMode::Jsonl && quiet))
    {
        snap.log_tail = logs.tail();
    }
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

pub fn inst_cube(global: &GlobalArgs) -> Result<CubeCLI> {
    installation(global)
        .cli()?
        .ok_or_else(|| OchetosError::coded(ErrorCode::ToolMissing, "core.workflow.requireCube"))
}

fn resolve_project_dir(explicit: Option<&Path>) -> Result<PathBuf> {
    let path = match explicit {
        Some(p) => p.to_path_buf(),
        None => std::env::current_dir()?,
    };
    Ok(dunce::canonicalize(path)?)
}

pub fn flash_options(hw: &TargetArgs) -> Result<FlashOptions> {
    if let Some(freq) = hw.swd_freq_khz
        && !FlashOptions::SWD_FREQUENCIES_KHZ.contains(&freq)
    {
        let valid = FlashOptions::SWD_FREQUENCIES_KHZ
            .map(|f| f.to_string())
            .join(", ");
        return Err(OchetosError::coded_args(
            ErrorCode::InvalidArgs,
            "cli.invalidSwdFreq",
            &[&freq.to_string(), &valid],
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

pub fn ensure_tools(
    cli: &CubeCLI,
    build: bool,
    programmer: bool,
    cancel: &CancelToken,
) -> Result<()> {
    let status = cli.tool_status(cancel)?;
    if build && let Some(issue) = status.build_issue {
        return Err(OchetosError::coded_msg(
            ErrorCode::ToolMissing,
            format!("{issue} {}", l10n::tr("cli.toolsMissingBuild")),
        ));
    }
    if programmer && let Some(issue) = status.programmer_issue {
        return Err(OchetosError::coded_msg(
            ErrorCode::ToolMissing,
            format!("{issue} {}", l10n::tr("cli.toolsMissingProgrammer")),
        ));
    }
    Ok(())
}

fn insert_project_selection(
    data: &mut serde_json::Map<String, Value>,
    snap: &WorkflowCapture,
    mode: OutputMode,
) {
    if mode == OutputMode::Jsonl {
        return;
    }
    if !snap.presets.is_empty() {
        data.insert("presets".into(), json!(snap.presets));
    }
    insert_opt(
        data,
        "selectedPreset",
        snap.selected_preset.as_ref().map(|p| json!(p)),
    );
    if !snap.targets.is_empty() {
        data.insert("targets".into(), json!(snap.targets));
    }
    insert_opt(
        data,
        "selectedTarget",
        snap.selected_target.as_ref().map(|t| json!(t)),
    );
}

fn insert_diagnostics(
    data: &mut serde_json::Map<String, Value>,
    snap: &WorkflowCapture,
    mode: OutputMode,
) {
    if mode != OutputMode::Jsonl && !snap.diagnostics.is_empty() {
        data.insert("diagnostics".into(), json!(snap.diagnostics));
    }
    if snap.omitted_diagnostics > 0 {
        data.insert("omittedDiagnostics".into(), json!(snap.omitted_diagnostics));
    }
    if !snap.log_tail.is_empty() {
        data.insert("logTail".into(), json!(snap.log_tail));
    }
}

fn attach_snap_tail(failure: CommandFailure, snap: &WorkflowCapture) -> CommandFailure {
    if snap.log_tail.is_empty() {
        return failure;
    }
    let mut obj = failure
        .partial_data
        .as_deref()
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    obj.entry("logTail").or_insert_with(|| json!(snap.log_tail));
    failure.with_data(Value::Object(obj))
}

fn insert_flash_summary(
    data: &mut serde_json::Map<String, Value>,
    connection: &ChipConnection,
    chip: &ChipInformation,
    snap: &WorkflowCapture,
    mode: OutputMode,
) {
    if mode != OutputMode::Jsonl {
        data.insert("connection".into(), connection_json(connection));
        data.insert(
            "chip".into(),
            chip_json(chip, connection_probe_sn(connection)),
        );
        insert_opt(
            data,
            "flashProgress",
            snap.progress.map(flash_progress_json),
        );
    }
    if let Some(usage) = snap.firmware_usage {
        data.insert(
            "usage".into(),
            json!({
                "flashBytes": usage.flash_bytes,
                "flashCapacity": usage.flash_capacity,
            }),
        );
    }
    if snap.application_started {
        data.insert("applicationStarted".into(), json!(true));
    }
}

fn attach_log_tail(
    failure: CommandFailure,
    mode: OutputMode,
    quiet: bool,
    logs: &StreamLogs,
) -> CommandFailure {
    if mode != OutputMode::Json && !(mode == OutputMode::Jsonl && quiet) {
        return failure;
    }
    if !matches!(
        failure.error.code(),
        ErrorCode::ToolFailed
            | ErrorCode::FlashUnverified
            | ErrorCode::ResetUnconfirmed
            | ErrorCode::Timeout
            | ErrorCode::Io
    ) {
        return failure;
    }
    let tail = logs.tail();
    if tail.is_empty() {
        return failure;
    }
    let mut obj = failure
        .partial_data
        .as_deref()
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let has_diagnostics = obj
        .get("diagnostics")
        .and_then(Value::as_array)
        .is_some_and(|arr| !arr.is_empty());
    let has_output =
        obj.contains_key("logTail") || obj.contains_key("stdout") || obj.contains_key("stderr");
    if has_diagnostics || has_output {
        return failure;
    }
    obj.insert("logTail".into(), json!(tail));
    failure.with_data(Value::Object(obj))
}

#[derive(Clone, Default)]
struct WorkflowCapture {
    presets: Vec<String>,
    selected_preset: Option<String>,
    targets: Vec<String>,
    selected_target: Option<String>,
    last_chip: Option<(ChipConnection, ChipInformation)>,
    progress: Option<FlashProgress>,
    firmware_usage: Option<FirmwareUsage>,
    application_started: bool,
    diagnostics: Vec<DiagnosticJson>,
    seen_diagnostics: HashSet<(String, usize, Option<usize>, String)>,
    omitted_diagnostics: usize,
    log_tail: String,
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
                Err(OchetosError::coded_args(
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
                let mut payload = serde_json::Map::new();
                payload.insert("names".into(), json!(names));
                insert_opt(&mut payload, "selected", selected.map(|s| json!(s)));
                emit_event(self.mode, "presets", Value::Object(payload));
            }
            WorkflowEvent::Targets { names, selected } => {
                snap.targets.clone_from(&names);
                snap.selected_target.clone_from(&selected);
                let mut payload = serde_json::Map::new();
                payload.insert("names".into(), json!(names));
                insert_opt(&mut payload, "selected", selected.map(|s| json!(s)));
                emit_event(self.mode, "targets", Value::Object(payload));
            }
            WorkflowEvent::BuiltArtifact { path, usage } => {
                let mut payload = serde_json::Map::new();
                payload.insert("path".into(), json!(path.display().to_string()));
                if let Some(u) = usage {
                    payload.insert("flashBytes".into(), json!(u.flash_bytes));
                    payload.insert("flashCapacity".into(), json!(u.flash_capacity));
                }
                emit_event(self.mode, "artifact", Value::Object(payload));
            }
            WorkflowEvent::ChipRead(conn, chip) => {
                let chip_val = *chip;
                let unchanged = snap
                    .last_chip
                    .as_ref()
                    .is_some_and(|(prev_conn, prev_chip)| {
                        prev_conn == &conn && prev_chip.same_target(&chip_val)
                    });
                if !unchanged {
                    emit_event(
                        self.mode,
                        "chip",
                        json!({
                            "connection": connection_json(&conn),
                            "chip": chip_json(&chip_val, connection_probe_sn(&conn)),
                        }),
                    );
                    snap.last_chip = Some((conn, chip_val));
                }
            }
            WorkflowEvent::FlashProgress(progress) => {
                snap.progress = Some(progress);
                emit_event(self.mode, "progress", flash_progress_json(progress));
            }
            WorkflowEvent::FirmwareUsage(usage) => {
                snap.firmware_usage = Some(usage);
            }
            WorkflowEvent::ApplicationStarted => {
                snap.application_started = true;
            }
            WorkflowEvent::ClearArtifact
            | WorkflowEvent::ToolsReady
            | WorkflowEvent::SelectedImage { .. }
            | WorkflowEvent::WriteEnded => {}
        }
    }
}

#[derive(Default)]
struct StreamBuffer {
    ansi: AnsiStreamParser,
    pending: String,
    oversized: bool,
}

impl StreamBuffer {
    // Skip oversized lines as a unit. A command line truncated in the middle of a
    // path must not be reinterpreted as a source location.
    fn push_diagnostics(
        &mut self,
        text: &str,
        mode: OutputMode,
        state: &Arc<Mutex<WorkflowCapture>>,
    ) {
        const LINE_LIMIT: usize = 64 * 1024;
        for part in text.split_inclusive(['\r', '\n']) {
            let complete = part.ends_with(['\r', '\n']);
            let content = part.trim_end_matches(['\r', '\n']);
            self.oversized |= self.pending.len() + content.len() > LINE_LIMIT;
            if !self.oversized {
                self.pending.push_str(content);
                if complete && !self.pending.is_empty() {
                    emit_diagnostic_line(mode, &self.pending, state);
                }
            }
            if self.oversized || complete {
                self.pending.clear();
            }
            if complete {
                self.oversized = false;
            }
        }
    }
}

struct StreamLogs {
    stdout: ToolLog,
    stderr: ToolLog,
    stdout_buf: Arc<Mutex<StreamBuffer>>,
    stderr_buf: Arc<Mutex<StreamBuffer>>,
    tail_buf: Arc<Mutex<String>>,
    mode: OutputMode,
    capture: Option<Arc<Mutex<WorkflowCapture>>>,
}

impl StreamLogs {
    fn new(
        mode: OutputMode,
        quiet: bool,
        emit_stream: bool,
        capture: Option<Arc<Mutex<WorkflowCapture>>>,
    ) -> Self {
        let stdout_buf = Arc::new(Mutex::new(StreamBuffer::default()));
        let stderr_buf = Arc::new(Mutex::new(StreamBuffer::default()));
        let tail_buf = Arc::new(Mutex::new(String::new()));
        let stdout = make_stream_sink(
            mode,
            quiet,
            true,
            emit_stream,
            stdout_buf.clone(),
            tail_buf.clone(),
            capture.clone(),
        );
        let stderr = make_stream_sink(
            mode,
            quiet,
            false,
            emit_stream,
            stderr_buf.clone(),
            tail_buf.clone(),
            capture.clone(),
        );
        Self {
            stdout,
            stderr,
            stdout_buf,
            stderr_buf,
            tail_buf,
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

    fn tail(&self) -> String {
        self.tail_buf
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .trim()
            .to_string()
    }

    fn flush(&self) {
        let Some(ref state) = self.capture else {
            return;
        };
        for buf in [&self.stdout_buf, &self.stderr_buf] {
            let tail =
                std::mem::take(&mut buf.lock().unwrap_or_else(PoisonError::into_inner).pending);
            if !tail.is_empty() {
                emit_diagnostic_line(self.mode, &tail, state);
            }
        }
    }
}

fn append_log_tail(tail: &mut String, plain: &str) {
    tail.push_str(plain);
    if tail.len() > MAX_LOG_TAIL_BYTES {
        let cut = tail.ceil_char_boundary(tail.len() - MAX_LOG_TAIL_BYTES);
        tail.drain(..cut);
    }
    let line_count = tail.lines().count();
    if line_count > MAX_LOG_TAIL_LINES {
        let skip = line_count - MAX_LOG_TAIL_LINES;
        if let Some((idx, _)) = tail.match_indices('\n').nth(skip - 1) {
            tail.drain(..=idx);
        }
    }
}

fn make_stream_sink(
    mode: OutputMode,
    quiet: bool,
    is_stdout: bool,
    emit_stream: bool,
    line_buf: Arc<Mutex<StreamBuffer>>,
    tail_buf: Arc<Mutex<String>>,
    capture: Option<Arc<Mutex<WorkflowCapture>>>,
) -> ToolLog {
    Arc::new(move |chunk: &str| {
        if mode == OutputMode::Jsonl && !quiet {
            let mut payload = serde_json::Map::new();
            if emit_stream {
                payload.insert(
                    "stream".into(),
                    json!(if is_stdout { "stdout" } else { "stderr" }),
                );
            }
            payload.insert("text".into(), json!(chunk));
            emit_event(mode, "log", Value::Object(payload));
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
        let keep_tail = mode == OutputMode::Json || (mode == OutputMode::Jsonl && quiet);
        if keep_tail || capture.is_some() {
            let mut buffer = line_buf.lock().unwrap_or_else(PoisonError::into_inner);
            for segment in buffer.ansi.parse(chunk) {
                if keep_tail {
                    let mut tail = tail_buf.lock().unwrap_or_else(PoisonError::into_inner);
                    append_log_tail(&mut tail, &segment.text);
                }
                if let Some(ref state) = capture {
                    buffer.push_diagnostics(&segment.text, mode, state);
                }
            }
        }
    })
}

fn emit_diagnostic_line(mode: OutputMode, plain: &str, state: &Arc<Mutex<WorkflowCapture>>) {
    let trimmed = plain.trim();
    if trimmed.starts_with("In file included from ") || trimmed.starts_with("from ") {
        return;
    }
    let Some(loc) = BuildDiagnosticLocation::parse(trimmed) else {
        return;
    };
    let diag = DiagnosticJson::from_location(loc, trimmed);
    if diag.message.starts_with("note:") {
        return;
    }
    let key = (
        diag.path.clone(),
        diag.line,
        diag.column,
        diag.message.clone(),
    );
    let mut snap = state.lock().unwrap_or_else(PoisonError::into_inner);
    if !snap.seen_diagnostics.insert(key) {
        return;
    }
    if snap.diagnostics.len() >= MAX_DIAGNOSTICS {
        snap.omitted_diagnostics += 1;
        return;
    }
    let mut payload = serde_json::Map::new();
    payload.insert("path".into(), json!(diag.path));
    payload.insert("line".into(), json!(diag.line));
    insert_opt(&mut payload, "column", diag.column.map(|c| json!(c)));
    payload.insert("message".into(), json!(diag.message));
    emit_event(mode, "diagnostic", Value::Object(payload));
    snap.diagnostics.push(diag);
}

fn sorted_entries(map: &HashMap<String, String>) -> Vec<(&String, &String)> {
    let mut entries: Vec<_> = map.iter().collect();
    entries.sort_by_key(|(k, _)| *k);
    entries
}

#[cfg(test)]
mod tests {
    use super::*;
    use ochetos_core::cube_cli::{OptionByteEntry, OptionBytesInfo, RdpLevel};

    #[test]
    fn diagnostics_filter_secondary_strip_prefix_dedup_and_cap() {
        let state = Arc::new(Mutex::new(WorkflowCapture::default()));
        emit_diagnostic_line(
            OutputMode::Json,
            "In file included from main.c:1:\n",
            &state,
        );
        emit_diagnostic_line(
            OutputMode::Json,
            "src/app.c:12:5: note: declared here\n",
            &state,
        );
        emit_diagnostic_line(OutputMode::Json, "src/app.c:20:3: error: boom\n", &state);
        emit_diagnostic_line(OutputMode::Json, "src/app.c:20:3: error: boom\n", &state);
        for i in 1..=30 {
            emit_diagnostic_line(
                OutputMode::Json,
                &format!("src/f{i}.c:{i}:1: warning: w{i}\n"),
                &state,
            );
        }
        let snap = state.lock().unwrap();
        assert_eq!(snap.diagnostics.len(), MAX_DIAGNOSTICS);
        assert_eq!(snap.omitted_diagnostics, 6);
        assert_eq!(snap.diagnostics[0].path, "src/app.c");
        assert_eq!(snap.diagnostics[0].line, 20);
        assert_eq!(snap.diagnostics[0].column, Some(3));
        assert_eq!(snap.diagnostics[0].message, "error: boom");
    }

    #[test]
    fn diagnostics_survive_split_escapes_carriage_returns_and_long_lines() {
        let state = Arc::new(Mutex::new(WorkflowCapture::default()));
        let logs = StreamLogs::new(OutputMode::Json, true, false, Some(state.clone()));
        logs.stderr()("building\r\x1b]8;;file:///tmp/main.c\x1b");
        logs.stdout()(&"x".repeat(80_000));
        logs.stdout()("ignored.c:2: error: oversized\r\n");
        logs.stderr()("\\main.c\x1b]8;;\x07:3:0: error: note: nested\r\n");
        logs.stderr()("last.c:6: warning: final");
        logs.flush();
        let snap = state.lock().unwrap();
        assert_eq!(snap.diagnostics.len(), 2);
        assert_eq!(snap.diagnostics[0].path, "main.c");
        assert_eq!(snap.diagnostics[0].message, "error: note: nested");
        assert_eq!(snap.diagnostics[1].message, "warning: final");
    }

    #[test]
    fn log_tail_bounds_lines_and_strips_ansi() {
        let logs = StreamLogs::new(OutputMode::Json, true, false, None);
        for i in 0..50 {
            logs.stdout()("\x1b[3");
            logs.stdout()(&format!("1mline-{i}\x1b[0m\n"));
        }
        let mut tail = logs.tail();
        assert!(tail.starts_with("line-20\n"));
        assert!(tail.lines().count() <= MAX_LOG_TAIL_LINES);
        assert!(!tail.contains("\x1b["));
        assert!(tail.contains("line-49"));
        assert!(!tail.contains("line-0\n"));

        let big = format!("{}\n", "x".repeat(MAX_LOG_TAIL_BYTES * 2));
        append_log_tail(&mut tail, &big);
        assert!(tail.len() <= MAX_LOG_TAIL_BYTES);
    }

    #[test]
    fn compact_chip_and_option_bytes_omit_redundant_fields() {
        let chip = ChipInformation {
            id: 0x410,
            name: Some("STM32F103".into()),
            flash_bytes: Some(64 * 1024),
            revision: None,
            bootloader: None,
            voltage: None,
            probe_serial_number: Some("SN1".into()),
        };
        let compact = chip_json(&chip, Some("SN1"));
        assert_eq!(compact["id"], "0x410");
        assert_eq!(compact["flashKiB"], 64);
        assert!(compact.get("idValue").is_none());
        assert!(compact.get("flashBytes").is_none());
        assert!(compact.get("revision").is_none());
        assert!(compact.get("probeSerialNumber").is_none());

        let ob = OptionBytesInfo {
            rdp_level: RdpLevel::Level1,
            rdp_value: Some("0xBB".into()),
            raw_output: String::new(),
            entries: vec![OptionByteEntry {
                name: "RDP".into(),
                value: "0xBB".into(),
                description: Some("Read protection".into()),
            }],
        };
        let rdp_only = option_bytes_json(&ob, true, false);
        assert_eq!(rdp_only["rdpLevel"], "level1");
        assert!(rdp_only.get("isReadProtected").is_none());
        assert!(rdp_only.get("entries").is_none());

        let normal = option_bytes_json(&ob, false, false);
        assert!(normal["entries"][0].get("description").is_none());
        let verbose = option_bytes_json(&ob, false, true);
        assert_eq!(verbose["entries"][0]["description"], "Read protection");
    }
}
