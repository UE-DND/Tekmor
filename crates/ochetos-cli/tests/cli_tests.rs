#![expect(clippy::unwrap_used, reason = "integration tests fail fast on unwrap")]

use serde_json::Value;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn ochetos_bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_ochetos"))
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "ochetos-cli-{label}-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn parse_single_json(stdout: &[u8]) -> Value {
    let text = std::str::from_utf8(stdout).unwrap();
    assert_eq!(
        text.lines().count(),
        1,
        "expected single JSON line, got: {text}"
    );
    serde_json::from_str(text).unwrap()
}

#[test]
fn invalid_args_emit_schema_v1_json_and_exit_2_across_languages() {
    for lang in ["en", "zh-Hans"] {
        let out = ochetos_bin()
            .args(["--lang", lang, "--json", "flash", "write", "--unknown-flag"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
        let json = parse_single_json(&out.stdout);
        assert_eq!(json["schemaVersion"], 1);
        assert_eq!(json["ok"], false);
        assert_eq!(json["error"]["code"], "invalid_args");
    }

    let out = ochetos_bin()
        .args(["--jsonl", "serial", "monitor"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let json = parse_single_json(&out.stdout);
    assert_eq!(json["schemaVersion"], 1);
    assert_eq!(json["command"], "serial.monitor");
    assert_eq!(json["event"], "result");
    assert_eq!(json["error"]["code"], "invalid_args");

    for (flag, value) in [
        ("--lines", "0"),
        ("--bytes", "0"),
        ("--until", ""),
        ("--until-regex", ""),
    ] {
        let zero = ochetos_bin()
            .args(["--json", "serial", "monitor", flag, value])
            .output()
            .unwrap();
        assert_eq!(zero.status.code(), Some(2));
        assert_eq!(
            parse_single_json(&zero.stdout)["error"]["code"],
            "invalid_args"
        );
    }

    let bad_hex = ochetos_bin()
        .args(["--json", "serial", "send", "--hex", "ZZ"])
        .output()
        .unwrap();
    assert_eq!(bad_hex.status.code(), Some(2));
    let bad_hex_json = parse_single_json(&bad_hex.stdout);
    assert_eq!(bad_hex_json["command"], "serial.send");
    assert_eq!(bad_hex_json["error"]["code"], "invalid_args");

    let bad_chip = ochetos_bin()
        .args(["--json", "flash", "erase", "--expect-chip-id", "0x12345"])
        .output()
        .unwrap();
    assert_eq!(bad_chip.status.code(), Some(2));
    let bad_chip_json = parse_single_json(&bad_chip.stdout);
    assert_eq!(bad_chip_json["error"]["code"], "invalid_args");
    assert!(
        bad_chip_json["error"]["message"]
            .as_str()
            .unwrap()
            .contains("0x12345")
    );
}

#[test]
fn preparser_ignores_json_flag_when_consumed_as_value() {
    let out = ochetos_bin()
        .args(["project", "build", "--preset", "--json", "--unknown-flag"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(
        out.stdout.is_empty(),
        "stdout should stay empty in human mode, got: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert_ne!(out.stderr, b"");
}

#[test]
fn version_and_tools_status_report_missing_toolchain_cleanly() {
    let tc_dir = TempDir::new("empty-tc");
    let ver = ochetos_bin()
        .args(["--toolchain-dir"])
        .arg(tc_dir.path())
        .args(["--version", "--json"])
        .output()
        .unwrap();
    assert_eq!(ver.status.code(), Some(0));
    let ver_json = parse_single_json(&ver.stdout);
    assert_eq!(ver_json["schemaVersion"], 1);
    assert_eq!(ver_json["ok"], true);
    assert_eq!(ver_json["command"], "version");
    assert_eq!(ver_json["data"]["cubeInstalled"], false);
    assert!(ver_json.get("error").is_none());

    let status = ochetos_bin()
        .args(["--toolchain-dir"])
        .arg(tc_dir.path())
        .args(["tools", "status", "--json"])
        .output()
        .unwrap();
    assert_eq!(status.status.code(), Some(0));
    let status_json = parse_single_json(&status.stdout);
    assert_eq!(status_json["data"]["cubeInstalled"], false);
    assert!(status_json["data"].get("status").is_none());

    let missing = ochetos_bin()
        .args(["--toolchain-dir"])
        .arg(tc_dir.path())
        .args(["flash", "identify", "--json"])
        .output()
        .unwrap();
    assert_eq!(missing.status.code(), Some(3));
    let missing_json = parse_single_json(&missing.stdout);
    assert_eq!(missing_json["command"], "flash.identify");
    assert_eq!(missing_json["error"]["code"], "tools_missing");
    assert!(missing_json.get("data").is_none());
    assert!(missing_json["error"].get("flashProgress").is_none());

    let bad_freq = ochetos_bin()
        .args(["--toolchain-dir"])
        .arg(tc_dir.path())
        .args([
            "--json",
            "flash",
            "identify",
            "--method",
            "swd",
            "--swd-freq-khz",
            "123",
        ])
        .output()
        .unwrap();
    assert_eq!(bad_freq.status.code(), Some(2));
    let bad_freq_json = parse_single_json(&bad_freq.stdout);
    assert_eq!(bad_freq_json["error"]["code"], "invalid_args");
}

#[test]
fn status_command_combines_version_toolchain_and_project_presets() {
    let root = TempDir::new("status-proj");
    let tc_dir = root.path().join("tc");
    let project_dir = root.path().join("proj");
    std::fs::create_dir_all(&project_dir).unwrap();
    std::fs::write(
        project_dir.join("CMakeLists.txt"),
        "cmake_minimum_required(VERSION 3.22)\n",
    )
    .unwrap();
    std::fs::write(
        project_dir.join("CMakePresets.json"),
        r#"{"version":3,"configurePresets":[{"name":"Debug"}]}"#,
    )
    .unwrap();

    let out = ochetos_bin()
        .args(["--toolchain-dir"])
        .arg(&tc_dir)
        .args(["status", "--project"])
        .arg(&project_dir)
        .arg("--json")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let json = parse_single_json(&out.stdout);
    assert_eq!(json["schemaVersion"], 1);
    assert_eq!(json["command"], "status");
    assert_eq!(json["data"]["cubeInstalled"], false);
    assert_eq!(
        json["data"]["project"]["presets"],
        serde_json::json!(["Debug"])
    );
    assert_eq!(std::fs::read_dir(&project_dir).unwrap().count(), 2);
}

#[test]
fn skill_install_respects_force_and_project_presets_stays_read_only() {
    let root = TempDir::new("skill-proj");
    let skill_dir = root.path().join("skill");
    let project_dir = root.path().join("proj");
    std::fs::create_dir_all(&project_dir).unwrap();
    std::fs::write(
        project_dir.join("CMakeLists.txt"),
        "cmake_minimum_required(VERSION 3.22)\n",
    )
    .unwrap();
    std::fs::write(
        project_dir.join("CMakePresets.json"),
        r#"{"version":3,"configurePresets":[{"name":"Release"},{"name":"Debug"},{"name":"Hidden","hidden":true}]}"#,
    )
    .unwrap();

    let first = ochetos_bin()
        .args(["skill", "install", "--dir"])
        .arg(&skill_dir)
        .arg("--json")
        .output()
        .unwrap();
    assert_eq!(first.status.code(), Some(0));
    let first_json = parse_single_json(&first.stdout);
    let target = std::path::PathBuf::from(first_json["data"]["target"].as_str().unwrap());
    assert_eq!(first_json["data"]["link"], skill_dir.display().to_string());
    assert!(skill_dir.join("SKILL.md").is_file());
    assert!(skill_dir.join("references/cli-contract.md").is_file());
    #[cfg(target_os = "macos")]
    assert!(
        std::fs::symlink_metadata(&skill_dir)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::MetadataExt as _;
        assert_ne!(
            std::fs::symlink_metadata(&skill_dir)
                .unwrap()
                .file_attributes()
                & 0x400,
            0
        );
    }

    // Re-running against the same bundled target is idempotent.
    let second = ochetos_bin()
        .args(["skill", "install", "--dir"])
        .arg(&skill_dir)
        .arg("--json")
        .output()
        .unwrap();
    assert_eq!(second.status.code(), Some(0));
    assert_eq!(
        std::fs::canonicalize(&skill_dir).unwrap(),
        std::fs::canonicalize(&target).unwrap()
    );
    assert_eq!(
        parse_single_json(&second.stdout)["data"],
        first_json["data"]
    );

    #[cfg(target_os = "macos")]
    {
        let other = root.path().join("other-skill");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("SKILL.md"), "other").unwrap();
        std::fs::remove_file(&skill_dir).unwrap();
        std::os::unix::fs::symlink(&other, &skill_dir).unwrap();

        let conflict = ochetos_bin()
            .args(["skill", "install", "--dir"])
            .arg(&skill_dir)
            .arg("--json")
            .output()
            .unwrap();
        assert_eq!(conflict.status.code(), Some(2));
        let conflict_json = parse_single_json(&conflict.stdout);
        assert_eq!(conflict_json["command"], "skill.install");
        assert_eq!(conflict_json["error"]["code"], "invalid_config");

        let ordinary = ochetos_bin()
            .args(["skill", "uninstall", "--dir"])
            .arg(&skill_dir)
            .arg("--json")
            .output()
            .unwrap();
        assert_eq!(ordinary.status.code(), Some(2));
        assert_eq!(std::fs::read_link(&skill_dir).unwrap(), other);
        let guarded = ochetos_bin()
            .args(["skill", "uninstall", "--dir"])
            .arg(&skill_dir)
            .args(["--if-matches-bundled", "--json"])
            .output()
            .unwrap();
        assert_eq!(guarded.status.code(), Some(0));
        assert_eq!(parse_single_json(&guarded.stdout)["data"]["removed"], false);

        let forced = ochetos_bin()
            .args(["skill", "install", "--dir"])
            .arg(&skill_dir)
            .args(["--force", "--json"])
            .output()
            .unwrap();
        assert_eq!(forced.status.code(), Some(0));
        assert_eq!(
            std::fs::read_to_string(other.join("SKILL.md")).unwrap(),
            "other"
        );
    }

    let uninstalled = ochetos_bin()
        .args(["skill", "uninstall", "--dir"])
        .arg(&skill_dir)
        .args(["--if-matches-bundled", "--json"])
        .output()
        .unwrap();
    assert_eq!(uninstalled.status.code(), Some(0));
    let uninstalled_json = parse_single_json(&uninstalled.stdout);
    assert_eq!(uninstalled_json["command"], "skill.uninstall");
    assert_eq!(uninstalled_json["data"]["removed"], true);
    assert_eq!(uninstalled_json["data"]["link"], first_json["data"]["link"]);
    assert!(target.join("SKILL.md").is_file());

    let again = ochetos_bin()
        .args(["skill", "uninstall", "--dir"])
        .arg(&skill_dir)
        .arg("--json")
        .output()
        .unwrap();
    assert_eq!(again.status.code(), Some(0));
    assert_eq!(parse_single_json(&again.stdout)["data"]["removed"], false);

    let presets = ochetos_bin()
        .args(["project", "presets", "--project"])
        .arg(&project_dir)
        .arg("--json")
        .output()
        .unwrap();
    assert_eq!(presets.status.code(), Some(0));
    let presets_json = parse_single_json(&presets.stdout);
    assert_eq!(
        presets_json["data"]["presets"],
        serde_json::json!(["Debug", "Release"])
    );
    // Project directory must remain untouched (only the 2 files we created).
    assert_eq!(std::fs::read_dir(&project_dir).unwrap().count(), 2);
}

#[cfg(target_os = "macos")]
fn write_mock_cube(tc_dir: &std::path::Path, script_body: &str) {
    use ochetos_core::cube_installation::CubeInstallation;
    use std::os::unix::fs::PermissionsExt;

    let ver_dir = tc_dir.join("cube").join(CubeInstallation::VERSION);
    let bin_dir = ver_dir.join("bin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    let cube_exe = bin_dir.join("cube");
    std::fs::write(&cube_exe, script_body).unwrap();
    std::fs::set_permissions(&cube_exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(ver_dir.join(".ochetos.sha256"), CubeInstallation::SHA256).unwrap();
}

#[cfg(target_os = "macos")]
#[test]
fn build_only_commands_reach_tool_discovery_without_flash_arguments() {
    let root = TempDir::new("build-without-device");
    let project = root.path().join("Board (Rev A)");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(project.join("CMakeLists.txt"), "project(blink C)\n").unwrap();
    write_mock_cube(root.path(), "#!/bin/sh\necho '[]'\n");

    for action in ["inspect", "configure", "build"] {
        let output = ochetos_bin()
            .arg("--toolchain-dir")
            .arg(root.path())
            .args(["--json", "project", action, "--project"])
            .arg(&project)
            .output()
            .unwrap();
        let json = parse_single_json(&output.stdout);
        assert_eq!(json["command"], format!("project.{action}"));
        assert_eq!(json["error"]["code"], "tools_missing", "{json}");
        assert_eq!(output.status.code(), Some(3));
    }
}

#[test]
fn raw_bin_without_addr_exits_2_with_missing_bin_address() {
    let root = TempDir::new("raw-bin");
    let tc_dir = root.path().join("tc");
    let bin = root.path().join("fw.bin");
    std::fs::write(&bin, [0x00, 0x20, 0x00, 0x20]).unwrap();

    let out = ochetos_bin()
        .args(["--toolchain-dir"])
        .arg(&tc_dir)
        .args(["--json", "flash", "write", "--file"])
        .arg(&bin)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let json = parse_single_json(&out.stdout);
    assert_eq!(json["command"], "flash.write");
    assert_eq!(json["error"]["code"], "missing_bin_address");
}

#[cfg(target_os = "macos")]
#[test]
fn cube_passthrough_preserves_streams_trailing_json_flag_and_exit_code() {
    let tc_dir = TempDir::new("mock-cube");
    write_mock_cube(
        tc_dir.path(),
        "#!/bin/sh\necho \"args:$*\"\necho \"diag:ok\" >&2\nexit 0\n",
    );

    // Ensure `--json` after `--` is forwarded to `cube` and stdout/stderr stay separated.
    let out = ochetos_bin()
        .args(["--toolchain-dir"])
        .arg(tc_dir.path())
        .args(["cube", "--", "--json", "bundle", "list"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stdout.contains("args:--json bundle list"),
        "got stdout: {stdout}"
    );
    assert!(stderr.contains("diag:ok"), "got stderr: {stderr}");

    write_mock_cube(tc_dir.path(), "#!/bin/sh\necho \"boom\" >&2\nexit 42\n");
    let fail = ochetos_bin()
        .args(["--toolchain-dir"])
        .arg(tc_dir.path())
        .args(["--json", "cube", "--", "bad-cmd"])
        .output()
        .unwrap();
    assert_eq!(fail.status.code(), Some(42));
    let fail_json = parse_single_json(&fail.stdout);
    assert_eq!(fail_json["command"], "cube");
    assert_eq!(fail_json["ok"], false);
    assert_eq!(fail_json["data"]["exitCode"], 42);
    assert!(fail_json["data"].get("stdout").is_none());
    assert!(
        fail_json["data"]["stderr"]
            .as_str()
            .unwrap()
            .contains("boom")
    );

    // `--jsonl` streams tagged log events without repeating `schemaVersion` or duplicating buffers.
    let stream_out = ochetos_bin()
        .args(["--toolchain-dir"])
        .arg(tc_dir.path())
        .args(["--jsonl", "cube", "--", "bad-cmd"])
        .output()
        .unwrap();
    assert_eq!(stream_out.status.code(), Some(42));
    let events: Vec<Value> = std::str::from_utf8(&stream_out.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert!(events.len() >= 2);
    let logs: Vec<&Value> = events.iter().filter(|e| e["event"] == "log").collect();
    assert_ne!(logs, [] as [&Value; 0]);
    for log in logs {
        assert!(log.get("schemaVersion").is_none());
        assert_eq!(log["stream"], "stderr");
    }
    let terminal = events.last().unwrap();
    assert_eq!(terminal["event"], "result");
    assert_eq!(terminal["schemaVersion"], 1);
    assert!(terminal["data"].get("stderr").is_none());

    // `--jsonl --quiet` suppresses raw `log` events while keeping failure stderr in `result.data`.
    let quiet_out = ochetos_bin()
        .args(["--toolchain-dir"])
        .arg(tc_dir.path())
        .args(["--jsonl", "-q", "cube", "--", "bad-cmd"])
        .output()
        .unwrap();
    assert_eq!(quiet_out.status.code(), Some(42));
    let quiet_json = parse_single_json(&quiet_out.stdout);
    assert_eq!(quiet_json["event"], "result");
    assert_eq!(quiet_json["schemaVersion"], 1);
    assert!(
        quiet_json["data"]["stderr"]
            .as_str()
            .unwrap()
            .contains("boom")
    );
}
