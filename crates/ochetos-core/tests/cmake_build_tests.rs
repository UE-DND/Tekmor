#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use ochetos_core::cmake_build::CMakeBuild;
use ochetos_core::command_runner::{CancelToken, noop_log};
use ochetos_core::cube_cli::CubeCLI;
use ochetos_core::project::CMakeSettings;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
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
    assert!(selection.directory.join(".ochetos-project").exists());
    assert!(
        selection
            .directory
            .join(".cmake/api/v1/reply/.ochetos-inputs")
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

#[test]
fn clean_all_caches_removes_only_identified_directories_and_preserves_other_entries() {
    let tmp = TempDir::new("cmake-clean-all");
    let cache = tmp.0.join("cache");
    let project = tmp.0.join("project");
    let first = cache.join("a".repeat(64));
    let second = cache.join("b".repeat(64));
    let unrelated = cache.join("unrelated");
    let uppercase = cache.join("C".repeat(64));
    let unowned_hash = cache.join("e".repeat(64));
    fs::create_dir_all(&first).unwrap();
    fs::create_dir_all(&second).unwrap();
    fs::create_dir_all(&unrelated).unwrap();
    fs::create_dir_all(&uppercase).unwrap();
    fs::create_dir_all(&unowned_hash).unwrap();
    fs::create_dir_all(&project).unwrap();
    fs::write(first.join(".ochetos-project"), b"/project/one").unwrap();
    fs::write(
        second.join("CMakeCache.txt"),
        b"CMAKE_HOME_DIRECTORY:INTERNAL=/project/two\n",
    )
    .unwrap();
    fs::write(cache.join("notes.txt"), b"keep").unwrap();
    fs::write(unowned_hash.join("keep.txt"), b"keep").unwrap();
    fs::write(project.join("CMakeLists.txt"), b"project(example NONE)").unwrap();
    fs::write(unrelated.join("keep.txt"), b"keep").unwrap();

    #[cfg(unix)]
    let symlink = {
        let path = cache.join("d".repeat(64));
        std::os::unix::fs::symlink(&project, &path).unwrap();
        path
    };

    let builder = CMakeBuild::new(&cache);
    let cancel = CancelToken::new();

    assert_eq!(builder.clean_all_caches(&cancel).unwrap(), 2);
    assert!(!first.exists());
    assert!(!second.exists());
    assert!(unrelated.join("keep.txt").is_file());
    assert!(uppercase.is_dir());
    assert!(unowned_hash.join("keep.txt").is_file());
    assert_eq!(fs::read(cache.join("notes.txt")).unwrap(), b"keep");
    assert!(project.join("CMakeLists.txt").is_file());
    #[cfg(unix)]
    assert!(
        fs::symlink_metadata(&symlink)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(builder.clean_all_caches(&cancel).unwrap(), 0);
}

#[test]
fn clean_all_caches_honors_cancellation_before_removing_cache_directories() {
    let tmp = TempDir::new("cmake-clean-all-cancel");
    let cache = tmp.0.join("cache");
    let first = cache.join("a".repeat(64));
    let second = cache.join("b".repeat(64));
    fs::create_dir_all(&first).unwrap();
    fs::create_dir_all(&second).unwrap();
    let cancel = CancelToken::new();
    cancel.cancel();

    assert!(matches!(
        CMakeBuild::new(&cache).clean_all_caches(&cancel),
        Err(ochetos_core::error::OchetosError::Cancelled)
    ));
    assert!(first.is_dir());
    assert!(second.is_dir());
}

#[test]
#[ignore = "requires OCHETOS_CUBE, installed build bundles and Unix Makefiles support"]
fn cmake_defaults_to_managed_ninja_and_preserves_preset_generators() {
    let tmp = TempDir::new("generators");
    let project = tmp.0.join("project");
    fs::create_dir(&project).unwrap();
    fs::write(
        project.join("CMakeLists.txt"),
        r#"cmake_minimum_required(VERSION 3.21)
set(CMAKE_SYSTEM_NAME Generic)
set(CMAKE_TRY_COMPILE_TARGET_TYPE STATIC_LIBRARY)
project(app C)
add_executable(app main.c)
target_link_options(app PRIVATE -nostdlib -Wl,-e,main)
set_target_properties(app PROPERTIES SUFFIX ".elf")
"#,
    )
    .unwrap();
    fs::write(project.join("main.c"), "int main(void) {return 0;}").unwrap();
    fs::write(project.join("toolchain.cmake"), "").unwrap();
    let presets = r#"{"version":3,"configurePresets":[
        {"name":"default"},
        {"name":"ninja","generator":"Ninja"},
        {"name":"inherited","inherits":"ninja"},
        {"name":"make","generator":"Unix Makefiles"},
        {"name":"inherited-make","inherits":"make"}
    ]}"#;
    fs::write(project.join("CMakePresets.json"), presets).unwrap();
    let cli =
        CubeCLI::new(std::env::var_os("OCHETOS_CUBE").unwrap().into(), None).setting_environment(
            HashMap::from([("CMAKE_GENERATOR".into(), "Unix Makefiles".into())]),
        );
    let builder = CMakeBuild::new(tmp.0.join("cache"));
    let cancel = CancelToken::new();
    let log = noop_log();
    let ninja = cli
        .tool_status(&cancel)
        .unwrap()
        .build_bundles
        .into_iter()
        .find(|bundle| bundle.name == "ninja")
        .unwrap()
        .path
        .unwrap();
    for (preset, generator) in [
        (None, "Ninja"),
        (Some("default"), "Ninja"),
        (Some("ninja"), "Ninja"),
        (Some("inherited"), "Ninja"),
        (Some("make"), "Unix Makefiles"),
        (Some("inherited-make"), "Unix Makefiles"),
    ] {
        let settings = CMakeSettings {
            configure_preset: preset.map(str::to_owned),
            toolchain_file: preset.is_none().then(|| "toolchain.cmake".to_owned()),
            ..CMakeSettings::default()
        };
        let selection = builder
            .configure(&project, &settings, &cli, false, false, &cancel, &log)
            .unwrap();
        let cache = fs::read_to_string(selection.directory.join("CMakeCache.txt")).unwrap();
        let actual = cache
            .lines()
            .find_map(|line| line.strip_prefix("CMAKE_GENERATOR:INTERNAL="));
        assert_eq!(actual, Some(generator), "{preset:?}");
        if generator == "Ninja" {
            let program = cache
                .lines()
                .find_map(|line| line.strip_prefix("CMAKE_MAKE_PROGRAM:FILEPATH="))
                .unwrap();
            assert!(
                fs::canonicalize(program)
                    .unwrap()
                    .starts_with(fs::canonicalize(&ninja).unwrap())
            );
        }
        assert!(
            builder
                .build("app", &selection, &cancel, &log)
                .unwrap()
                .is_file()
        );
    }
    assert_eq!(
        fs::read_to_string(project.join("CMakePresets.json")).unwrap(),
        presets
    );
}
