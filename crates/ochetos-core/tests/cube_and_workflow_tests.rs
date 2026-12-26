#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use ochetos_core::cmake_build::CMakeBuild;
use ochetos_core::command_runner::{CancelToken, noop_log};
use ochetos_core::cube_cli::{
    ChipConnection, ChipInformation, CubeCLI, CubeProgrammer, OptionBytesInfo,
};
use ochetos_core::hardware::STLinkProbe;
use ochetos_core::project::{CMakeSettings, FlashMethod, FlashOptions, ProjectConfiguration};
use ochetos_core::stm32_workflow::{
    ConfirmedTarget, STM32Workflow, WorkflowAction, WorkflowContext, WorkflowEvent,
    WorkflowInteraction, WorkflowOutcome,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;
use uuid::Uuid;

struct TempDir(PathBuf);
impl TempDir {
    fn new(prefix: &str) -> Self {
        let path = std::env::temp_dir().join(format!("ochetos-{prefix}-{}", Uuid::new_v4()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn minimal_bin() -> Vec<u8> {
    let mut bytes = Vec::with_capacity(64);
    bytes.extend_from_slice(&0x2002_0000u32.to_le_bytes());
    bytes.extend_from_slice(&0x0800_0101u32.to_le_bytes());
    bytes.resize(64, 0);
    bytes
}

fn test_programmer(cli: CubeCLI) -> CubeProgrammer {
    let probe = STLinkProbe {
        id: 1,
        label: "ST-LINK".into(),
        serial_number: Some("001122334455".into()),
    };
    CubeProgrammer::with_hooks(
        cli,
        Box::new(|_| Ok(true)),
        Box::new(move || Ok(vec![probe.clone()])),
        Box::new(|| Ok(Vec::new())),
        Box::new(ochetos_core::error::programming_deadline),
        Duration::from_secs(12),
    )
}

struct MockInteraction {
    probe: STLinkProbe,
    events: Rc<RefCell<Vec<WorkflowEvent>>>,
}

impl WorkflowInteraction for MockInteraction {
    fn select_flash_connection(
        &self,
        method: FlashMethod,
    ) -> ochetos_core::error::Result<(ChipConnection, usize)> {
        assert_eq!(method, FlashMethod::Swd);
        Ok((ChipConnection::Swd(self.probe.clone()), 1))
    }

    fn check_tools(
        &self,
        _build: bool,
        _programmer: bool,
        _cancel: &CancelToken,
    ) -> ochetos_core::error::Result<()> {
        Ok(())
    }

    fn receive(&self, event: WorkflowEvent) {
        self.events.borrow_mut().push(event);
    }
}

#[test]
fn cube_bundle_update_publishes_verified_version_and_aborts_broken_candidate() {
    let tmp = TempDir::new("bundle-update");
    let cube_home = tmp.0.join("cube");
    let registry = cube_home.join("bundles");
    support::create_bundle_in_registry(&registry, "cmake", "3.28.0");
    support::create_bundle_in_registry(&registry, "ninja", "1.11.1");
    support::create_bundle_in_registry(&registry, "gnu-tools-for-stm32", "12.3.1");

    let cli = support::mock_cube_cli(&cube_home, HashMap::new());
    let cancel = CancelToken::new();
    let log = noop_log();

    let status = cli.tool_status(&cancel).unwrap();
    assert!(status.build_issue.is_none());

    // Valid update publishes atomically
    cli.update_bundle("cmake", "3.29.0", &cancel, &log).unwrap();
    let updated_status = cli.tool_status(&cancel).unwrap();
    let cmake_bundle = updated_status
        .build_bundles
        .iter()
        .find(|b| b.name == "cmake")
        .unwrap();
    assert_eq!(cmake_bundle.version, "3.29.0");
    let prev_cmake = updated_status
        .previous_bundles
        .iter()
        .find(|b| b.name == "cmake" && b.version == "3.28.0")
        .unwrap();

    // Broken replacement fails verification BEFORE publishing into registry
    let broken_cli = support::mock_cube_cli(
        &cube_home,
        HashMap::from([("MOCK_BROKEN_BUNDLE".into(), "1".into())]),
    );
    assert!(
        broken_cli
            .update_bundle("cmake", "3.30.0", &cancel, &log)
            .is_err()
    );
    assert!(!registry.join("cmake").join("3.30.0").exists());

    // Restore older version cleanly removes 3.29.0
    cli.restore_previous_bundle(prev_cmake, cmake_bundle, &cancel, &log)
        .unwrap();
    assert!(!registry.join("cmake").join("3.29.0").exists());
    assert!(registry.join("cmake").join("3.28.0").exists());
}

#[test]
fn cube_bundle_uninstall_enforces_snapshot_and_preserves_other_bundles() {
    use ochetos_core::error::ErrorCode;

    let tmp = TempDir::new("bundle-uninstall");
    let cube_home = tmp.0.join("cube");
    let registry = cube_home.join("bundles");
    support::create_bundle_in_registry(&registry, "cmake", "3.27.0");
    support::create_bundle_in_registry(&registry, "cmake", "3.28.0");
    support::create_bundle_in_registry(&registry, "cmake", "3.29.0");
    support::create_bundle_in_registry(&registry, "ninja", "1.11.1");
    support::create_bundle_in_registry(&registry, "gnu-tools-for-stm32", "12.3.1");
    // Corrupt intermediate version so fallback resolves to idx > 0 (3.27.0)
    let broken_exe = registry
        .join("cmake")
        .join("3.28.0")
        .join("bin")
        .join(format!("cmake{}", std::env::consts::EXE_SUFFIX));
    fs::write(&broken_exe, b"not executable").unwrap();

    let cli = support::mock_cube_cli(&cube_home, HashMap::new());
    let cancel = CancelToken::new();
    let log = noop_log();

    let initial_status = cli.tool_status(&cancel).unwrap();
    let cmake_versions: Vec<_> = initial_status
        .installed_versions
        .iter()
        .filter(|b| b.name == "cmake")
        .cloned()
        .collect();
    // Complete installed snapshot includes active (3.29.0), corrupt (3.28.0), and fallback (3.27.0)
    assert_eq!(cmake_versions.len(), 3);
    assert!(cmake_versions.iter().any(|b| b.version == "3.27.0"));
    assert!(cmake_versions.iter().any(|b| b.version == "3.28.0"));
    assert!(cmake_versions.iter().any(|b| b.version == "3.29.0"));

    // Unsupported bundle name fails with InvalidArgs and leaves registry intact
    assert_eq!(
        cli.uninstall_bundle("unknown-tool", &cmake_versions, &cancel, &log)
            .unwrap_err()
            .code(),
        ErrorCode::InvalidArgs
    );

    // Empty, partial, or cross-bundle snapshots fail with TargetChanged without deleting anything
    assert_eq!(
        cli.uninstall_bundle("cmake", &[], &cancel, &log)
            .unwrap_err()
            .code(),
        ErrorCode::TargetChanged
    );
    assert_eq!(
        cli.uninstall_bundle("cmake", &cmake_versions[..1], &cancel, &log)
            .unwrap_err()
            .code(),
        ErrorCode::TargetChanged
    );
    let ninja_versions: Vec<_> = initial_status
        .installed_versions
        .iter()
        .filter(|b| b.name == "ninja")
        .cloned()
        .collect();
    assert_eq!(
        cli.uninstall_bundle("cmake", &ninja_versions, &cancel, &log)
            .unwrap_err()
            .code(),
        ErrorCode::TargetChanged
    );
    assert!(registry.join("cmake").join("3.27.0").exists());
    assert!(registry.join("cmake").join("3.28.0").exists());
    assert!(registry.join("cmake").join("3.29.0").exists());

    // Pre-cancelled token aborts before removing any bundle
    let cancelled = CancelToken::new();
    cancelled.cancel();
    assert_eq!(
        cli.uninstall_bundle("cmake", &cmake_versions, &cancelled, &log)
            .unwrap_err()
            .code(),
        ErrorCode::Cancelled
    );
    assert!(registry.join("cmake").join("3.29.0").exists());

    // Matching snapshot removes all installed versions of cmake while leaving other bundles intact
    cli.uninstall_bundle("cmake", &cmake_versions, &cancel, &log)
        .unwrap();
    assert!(!registry.join("cmake").join("3.27.0").exists());
    assert!(!registry.join("cmake").join("3.28.0").exists());
    assert!(!registry.join("cmake").join("3.29.0").exists());
    assert!(registry.join("ninja").join("1.11.1").exists());
    assert!(registry.join("gnu-tools-for-stm32").join("12.3.1").exists());

    let status = cli.tool_status(&cancel).unwrap();
    let cmake = status
        .build_bundles
        .iter()
        .find(|b| b.name == "cmake")
        .unwrap();
    assert!(!cmake.installed);
    assert!(status.build_issue.is_some());
    assert!(!status.installed_versions.iter().any(|b| b.name == "cmake"));

    // Uninstalling an absent bundle fails with ToolMissing
    assert_eq!(
        cli.uninstall_bundle("cmake", &cmake_versions, &cancel, &log)
            .unwrap_err()
            .code(),
        ErrorCode::ToolMissing
    );
}

#[test]
fn enumeration_failure_stops_before_programmer_is_invoked() {
    let cli = CubeCLI::new(PathBuf::from("unused"), None);
    let programmer = CubeProgrammer::with_hooks(
        cli,
        Box::new(|_| Err(ochetos_core::error::OchetosError::msg("enumeration failed"))),
        Box::new(|| panic!("unexpected probe query")),
        Box::new(|| panic!("unexpected DFU query")),
        Box::new(ochetos_core::error::programming_deadline),
        Duration::from_secs(1),
    );
    let connection = ChipConnection::Swd(STLinkProbe {
        id: 1,
        label: "probe".into(),
        serial_number: None,
    });
    let err = programmer
        .read(
            &connection,
            &FlashOptions::default(),
            &CancelToken::new(),
            &noop_log(),
        )
        .unwrap_err();
    assert!(err.to_string().contains("enumeration failed"));
}

#[test]
fn programmer_reads_chip_option_bytes_dumps_flash_and_enforces_dump_completeness() {
    let tmp = TempDir::new("programmer");
    let cube_home = tmp.0.join("cube");
    let registry = cube_home.join("bundles");
    support::create_bundle_in_registry(&registry, "programmer", "2.18.0");
    let cli = support::mock_cube_cli(&cube_home, HashMap::new());
    let cancel = CancelToken::new();
    let log = noop_log();

    let probe = STLinkProbe {
        id: 1,
        label: "ST-LINK".into(),
        serial_number: Some("001122334455".into()),
    };
    let prog = test_programmer(cli);
    let chip = prog
        .read(
            &ChipConnection::Swd(probe.clone()),
            &FlashOptions::default(),
            &cancel,
            &log,
        )
        .unwrap();
    assert_eq!(chip.name.as_deref(), Some("STM32F407"));
    assert_eq!(chip.flash_bytes, Some(1024 * 1024));

    let ob: OptionBytesInfo = prog
        .read_option_bytes(
            &ChipConnection::Swd(probe.clone()),
            &FlashOptions::default(),
            &cancel,
            &log,
        )
        .unwrap();
    assert!(!ob.is_read_protected());

    let dump_ok = tmp.0.join("dump.bin");
    let dumped = prog
        .dump_flash(
            &ChipConnection::Swd(probe.clone()),
            &chip,
            &dump_ok,
            &FlashOptions::default(),
            &cancel,
            &log,
        )
        .unwrap();
    assert_eq!(dumped, 1024 * 1024);

    let trunc_cli = support::mock_cube_cli(
        &cube_home,
        HashMap::from([("MOCK_TRUNCATED_DUMP".into(), "1".into())]),
    );
    let trunc_prog = test_programmer(trunc_cli);
    assert!(
        trunc_prog
            .dump_flash(
                &ChipConnection::Swd(probe.clone()),
                &chip,
                &tmp.0.join("short.bin"),
                &FlashOptions::default(),
                &cancel,
                &log,
            )
            .is_err()
    );

    // Timeout preserves partial stderr diagnostics
    let slow_cli = support::mock_cube_cli(
        &cube_home,
        HashMap::from([("MOCK_PROGRAMMER_SLEEP_MS".into(), "5000".into())]),
    );
    let slow_probe = probe.clone();
    let slow_prog = CubeProgrammer::with_hooks(
        slow_cli,
        Box::new(|_| Ok(true)),
        Box::new(move || Ok(vec![slow_probe.clone()])),
        Box::new(|| Ok(Vec::new())),
        Box::new(|_, _| Duration::from_millis(80)),
        Duration::from_millis(80),
    );
    let captured = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let cap_clone = captured.clone();
    let cap_log: ochetos_core::command_runner::ToolLog = std::sync::Arc::new(move |chunk| {
        cap_clone.lock().unwrap().push_str(chunk);
    });
    let err = slow_prog
        .reset_target(
            &ChipConnection::Swd(probe),
            &chip,
            &FlashOptions::default(),
            &cancel,
            &cap_log,
        )
        .unwrap_err();
    assert_ne!(err.to_string(), "");
    assert!(
        captured
            .lock()
            .unwrap()
            .contains("partial stderr before stall")
    );
}

#[test]
fn stm32_workflow_builds_flashes_and_enforces_confirmation_for_standalone_bin_and_erase() {
    let tmp = TempDir::new("workflow");
    let cube_home = tmp.0.join("cube");
    let registry = cube_home.join("bundles");
    let cache = tmp.0.join("cache");
    let project = tmp.0.join("proj");
    fs::create_dir_all(&project).unwrap();
    fs::write(project.join("CMakeLists.txt"), b"project(app)\n").unwrap();
    fs::write(project.join("CMakePresets.json"), b"{}").unwrap();
    support::create_bundle_in_registry(&registry, "cmake", "3.28.0");
    support::create_bundle_in_registry(&registry, "ninja", "1.11.1");
    support::create_bundle_in_registry(&registry, "gnu-tools-for-stm32", "12.3.1");
    support::create_bundle_in_registry(&registry, "programmer", "2.18.0");

    let cli = support::mock_cube_cli(&cube_home, HashMap::new());
    let probe = STLinkProbe {
        id: 1,
        label: "ST-LINK".into(),
        serial_number: Some("001122334455".into()),
    };
    let workflow = STM32Workflow::with_builder(CMakeBuild::new(&cache), Box::new(test_programmer));
    let cancel = CancelToken::new();
    let log = noop_log();
    let events = Rc::new(RefCell::new(Vec::new()));
    let interaction = MockInteraction {
        probe: probe.clone(),
        events: events.clone(),
    };

    let config = ProjectConfiguration {
        cmake: CMakeSettings {
            configure_preset: Some("Debug".into()),
            target: Some("app".into()),
            ..CMakeSettings::default()
        },
        flash: FlashMethod::Swd,
        ..ProjectConfiguration::default()
    };

    let ctx = WorkflowContext {
        project: Some(project),
        configuration: config.clone(),
        cube: Some(cli.clone()),
        confirmed_target: None,
        target_connection: None,
        configure_fresh: false,
    };

    let outcome = workflow
        .execute(WorkflowAction::Run, &ctx, &interaction, &cancel, &log)
        .unwrap();
    assert_eq!(outcome, WorkflowOutcome::Flashed);
    assert!(
        events
            .borrow()
            .iter()
            .any(|e| matches!(e, WorkflowEvent::BuiltArtifact { .. }))
    );

    // Mismatching ConfirmedTarget is rejected before EraseFlash executes
    let wrong_target = ConfirmedTarget {
        connection: ChipConnection::Swd(probe.clone()),
        chip: ChipInformation {
            id: 0x411,
            name: Some("STM32F207".into()),
            flash_bytes: Some(512 * 1024),
            revision: None,
            bootloader: None,
            voltage: None,
            probe_serial_number: Some("001122334455".into()),
        },
    };
    let ctx_wrong = WorkflowContext {
        project: None,
        configuration: config.clone(),
        cube: Some(cli.clone()),
        confirmed_target: Some(wrong_target),
        target_connection: None,
        configure_fresh: false,
    };
    let erase_mismatch = workflow.execute(
        WorkflowAction::EraseFlash,
        &ctx_wrong,
        &interaction,
        &cancel,
        &log,
    );
    assert!(erase_mismatch.is_err());

    let bin_file = tmp.0.join("standalone.bin");
    fs::write(&bin_file, minimal_bin()).unwrap();
    for action in [
        WorkflowAction::Flash {
            file: bin_file.clone(),
            address: Some(0x0800_0000),
            standalone: true,
        },
        WorkflowAction::EraseFlash,
    ] {
        let err = workflow
            .execute(action, &ctx, &interaction, &cancel, &log)
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            ochetos_core::l10n::tr("error.confirmRequired")
        );
    }

    let confirmed = ConfirmedTarget {
        connection: ChipConnection::Swd(probe),
        chip: ChipInformation {
            id: 0x413,
            name: Some("STM32F407".into()),
            flash_bytes: Some(1024 * 1024),
            revision: Some("Rev Z".into()),
            bootloader: None,
            voltage: None,
            probe_serial_number: Some("001122334455".into()),
        },
    };
    let ctx_confirmed = WorkflowContext {
        project: None,
        configuration: config,
        cube: Some(cli),
        confirmed_target: Some(confirmed),
        target_connection: None,
        configure_fresh: false,
    };
    // Confirmation alone must never supply a default address for raw bytes.
    for address in [None, Some(0x1_0000_0000)] {
        let err = workflow
            .execute(
                WorkflowAction::Flash {
                    file: bin_file.clone(),
                    address,
                    standalone: true,
                },
                &ctx_confirmed,
                &interaction,
                &cancel,
                &log,
            )
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            ochetos_core::l10n::tr("core.image.missingBinaryAddress")
        );
    }
    let erased = workflow
        .execute(
            WorkflowAction::EraseFlash,
            &ctx_confirmed,
            &interaction,
            &cancel,
            &log,
        )
        .unwrap();
    assert_eq!(erased, WorkflowOutcome::FlashErased);

    let flashed_bin = workflow
        .execute(
            WorkflowAction::Flash {
                file: bin_file,
                address: Some(0x0800_0000),
                standalone: true,
            },
            &ctx_confirmed,
            &interaction,
            &cancel,
            &log,
        )
        .unwrap();
    assert_eq!(flashed_bin, WorkflowOutcome::Flashed);
}
