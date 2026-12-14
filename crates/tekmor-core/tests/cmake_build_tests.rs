#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use tekmor_core::cmake_build::CMakeBuild;
use tekmor_core::command_runner::{CancelToken, noop_log};
use tekmor_core::project::CMakeSettings;
use uuid::Uuid;

struct TempDir(PathBuf);
impl TempDir {
    fn new(prefix: &str) -> Self {
        let path = std::env::temp_dir().join(format!("tekmor-{prefix}-{}", Uuid::new_v4()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn setup_default_bundles(registry: &std::path::Path) {
    support::create_bundle_in_registry(registry, "cmake", "3.28.0");
    support::create_bundle_in_registry(registry, "ninja", "1.11.1");
    support::create_bundle_in_registry(registry, "gnu-tools-for-stm32", "12.3.1");
}

#[test]
fn import_checks_cmake_and_reads_visible_presets_without_writing_to_the_project() {
    let temp = TempDir::new("import");
    let dir = &temp.0;
    assert!(CMakeBuild::project_presets(dir).is_err());
    fs::write(dir.join("CMakeLists.txt"), b"project(example NONE)").unwrap();
    assert_eq!(
        CMakeBuild::project_presets(dir).unwrap(),
        Vec::<String>::new()
    );
    let shared = dir.join("CMakePresets.json");
    let user = dir.join("CMakeUserPresets.json");
    let source = r#"{"configurePresets":[{"name":"Release"},{"name":"base","hidden":true}]}"#;
    fs::write(&shared, source).unwrap();
    fs::write(&user, "{").unwrap();
    assert!(CMakeBuild::project_presets(dir).is_err());
    let local = concat!(
        "\u{feff}",
        r#"{"configurePresets":[{"name":"Debug"},{"name":"Release"}]}"#
    );
    fs::write(&user, local).unwrap();
    assert_eq!(
        CMakeBuild::project_presets(dir).unwrap(),
        ["Debug", "Release"]
    );
    assert_eq!(fs::read_to_string(shared).unwrap(), source);
    assert_eq!(fs::read_to_string(user).unwrap(), local);
    assert_eq!(fs::read_dir(dir).unwrap().count(), 3);
}

#[test]
fn configure_parses_presets_file_api_targets_and_builds_artifact() {
    let tmp = TempDir::new("cmake-flow");
    let cube_home = tmp.0.join("cube");
    let registry = cube_home.join("bundles");
    let cache = tmp.0.join("cache");
    let project = tmp.0.join("firmware-proj");
    fs::create_dir_all(&project).unwrap();
    fs::write(project.join("CMakeLists.txt"), b"project(app)\n").unwrap();
    fs::write(project.join("CMakePresets.json"), b"{}").unwrap();
    setup_default_bundles(&registry);

    let cli = support::mock_cube_cli(&cube_home, HashMap::new());
    let builder = CMakeBuild::new(&cache);
    let cancel = CancelToken::new();
    let log = noop_log();

    let presets = builder.presets(&project, &cli, &cancel, &log).unwrap();
    assert_eq!(presets, vec!["Debug".to_string(), "Release".to_string()]);

    let settings = CMakeSettings {
        configure_preset: Some("Debug".into()),
        target: Some("app".into()),
        ..CMakeSettings::default()
    };
    let selection = builder
        .configure(&project, &settings, &cli, false, false, &cancel, &log)
        .unwrap();
    assert_eq!(selection.targets, vec!["app".to_string()]);
    assert!(selection.directory.starts_with(&cache));
    assert!(selection.directory.join(".tekmor-project").exists());
    assert!(
        selection
            .directory
            .join(".cmake/api/v1/reply/.tekmor-inputs")
            .exists()
    );

    // Prefer cached build when fingerprint matches
    let cached = builder
        .configure(&project, &settings, &cli, false, true, &cancel, &log)
        .unwrap();
    assert_eq!(cached.directory, selection.directory);

    let artifact = builder.build("app", &selection, &cancel, &log).unwrap();
    assert!(artifact.starts_with(&selection.directory));
    assert!(artifact.is_file());

    // Bundle identity must still isolate caches when the managed Ninja changes.
    support::create_bundle_in_registry(&registry, "ninja", "1.12.1");
    let upgraded = builder
        .configure(&project, &settings, &cli, false, true, &cancel, &log)
        .unwrap();
    assert_ne!(upgraded.directory, selection.directory);
    assert!(artifact.is_file());
}

#[test]
fn clean_cache_removes_only_target_project_cache_and_preserves_siblings_and_sources() {
    let tmp = TempDir::new("cmake-clean");
    let cube_home = tmp.0.join("cube");
    let registry = cube_home.join("bundles");
    let cache = tmp.0.join("cache");
    let proj_a = tmp.0.join("proj-a");
    let proj_b = tmp.0.join("proj-b");
    for p in [&proj_a, &proj_b] {
        fs::create_dir_all(p).unwrap();
        fs::write(p.join("CMakeLists.txt"), b"project(app)\n").unwrap();
        fs::write(p.join("CMakePresets.json"), b"{}").unwrap();
    }
    setup_default_bundles(&registry);

    let cli = support::mock_cube_cli(&cube_home, HashMap::new());
    let builder = CMakeBuild::new(&cache);
    let cancel = CancelToken::new();
    let log = noop_log();
    let settings = CMakeSettings {
        configure_preset: Some("Debug".into()),
        target: Some("app".into()),
        ..CMakeSettings::default()
    };

    let sel_a = builder
        .configure(&proj_a, &settings, &cli, false, false, &cancel, &log)
        .unwrap();
    let sel_b = builder
        .configure(&proj_b, &settings, &cli, false, false, &cancel, &log)
        .unwrap();
    assert!(sel_a.directory.exists());
    assert!(sel_b.directory.exists());

    builder.clean_cache(&proj_a, &cancel).unwrap();

    assert!(!sel_a.directory.exists());
    assert!(sel_b.directory.exists());
    assert!(proj_a.join("CMakeLists.txt").exists());
    assert!(proj_a.join("CMakePresets.json").exists());
}
