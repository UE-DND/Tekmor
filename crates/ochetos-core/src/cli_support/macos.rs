use super::CliInstallStatus;
use crate::command_runner::{CancelToken, CommandRunner, noop_log};
use crate::error::{ErrorCode, OchetosError, Result};
use crate::l10n;
use std::path::{Path, PathBuf};
use std::time::Duration;
#[cfg(test)]
use uuid::Uuid;

/// Canonical symlink destination for the macOS `ochetos` CLI binary.
pub(super) const MACOS_CLI_LINK_PATH: &str = "/usr/local/bin/ochetos";

fn resolve_link_target(link_path: &Path, raw: &Path) -> Result<PathBuf> {
    let candidate = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        link_path
            .parent()
            .unwrap_or_else(|| Path::new("/"))
            .join(raw)
    };
    match dunce::canonicalize(&candidate) {
        Ok(path) => Ok(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(candidate),
        Err(e) => Err(e.into()),
    }
}

pub(super) fn status(expected_target: PathBuf) -> Result<CliInstallStatus> {
    let link = PathBuf::from(MACOS_CLI_LINK_PATH);
    let meta = match std::fs::symlink_metadata(&link) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(CliInstallStatus::NotInstalled {
                bundled: expected_target,
            });
        }
        Err(e) => return Err(e.into()),
    };
    if meta.file_type().is_symlink() {
        let resolved = resolve_link_target(&link, &std::fs::read_link(&link)?)?;
        if resolved == expected_target {
            return Ok(CliInstallStatus::Installed {
                path: link,
                target: expected_target,
            });
        }
        return Ok(CliInstallStatus::Conflicting { target: resolved });
    }
    Ok(CliInstallStatus::Occupied {
        is_dir: meta.file_type().is_dir(),
        path: link,
    })
}

fn has_cli_link(link_path: &Path) -> Result<bool> {
    match std::fs::symlink_metadata(link_path) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err.into()),
        Ok(meta) if !meta.file_type().is_symlink() => {
            let key = if meta.file_type().is_dir() {
                "core.cli.targetIsDirectory"
            } else {
                "core.cli.targetOccupied"
            };
            Err(OchetosError::coded_args(
                ErrorCode::InvalidConfig,
                key,
                &[&link_path.display().to_string()],
            ))
        }
        Ok(_) => Ok(true),
    }
}

/// Creates the macOS CLI symlink, trying unprivileged creation first and falling
/// back to `osascript` administrator privileges.
pub(super) fn install_cli_symlink(cli_path: &Path, link_path: &Path) -> Result<()> {
    let cli_str = cli_path.to_str().ok_or_else(|| {
        OchetosError::coded(ErrorCode::InvalidArgs, "core.cli.invalidInstallPath")
    })?;
    let link_str = link_path.to_str().ok_or_else(|| {
        OchetosError::coded(ErrorCode::InvalidArgs, "core.cli.invalidInstallPath")
    })?;
    if !is_safe_install_path(cli_str) || !is_safe_install_path(link_str) {
        return Err(OchetosError::coded(
            ErrorCode::InvalidArgs,
            "core.cli.invalidInstallPath",
        ));
    }
    let parent = link_path.parent().ok_or_else(|| {
        OchetosError::coded(ErrorCode::InvalidArgs, "core.cli.invalidInstallPath")
    })?;
    let canonical_cli = dunce::canonicalize(cli_path)?;

    if has_cli_link(link_path)? {
        let target = resolve_link_target(link_path, &std::fs::read_link(link_path)?)?;
        if target == canonical_cli {
            return Ok(());
        }
        return Err(OchetosError::coded_args(
            ErrorCode::InvalidConfig,
            "settings.cli.conflicting",
            &[&target.display().to_string()],
        ));
    }
    if try_unprivileged_symlink(&canonical_cli, link_path, parent)? {
        return Ok(());
    }

    let shell_cmd = format!(
        "mkdir -p {} && [ ! -e {dest} ] && [ ! -L {dest} ] && ln -sh {} {dest}",
        shell_single_quote(parent.to_str().ok_or_else(|| OchetosError::coded(
            ErrorCode::InvalidArgs,
            "core.cli.invalidInstallPath"
        ))?),
        shell_single_quote(canonical_cli.to_str().ok_or_else(|| OchetosError::coded(
            ErrorCode::InvalidArgs,
            "core.cli.invalidInstallPath"
        ))?),
        dest = shell_single_quote(link_str),
    );
    authorize(&shell_cmd, "core.cli.installFailed")?;
    Ok(())
}

/// Removes the macOS CLI symlink if present, refusing to delete non-symlink files or directories.
///
/// Tries unprivileged removal first and falls back to `osascript` administrator privileges.
pub(super) fn uninstall_cli_symlink(link_path: &Path) -> Result<()> {
    let link_str = link_path.to_str().ok_or_else(|| {
        OchetosError::coded(ErrorCode::InvalidArgs, "core.cli.invalidInstallPath")
    })?;
    if !is_safe_install_path(link_str) {
        return Err(OchetosError::coded(
            ErrorCode::InvalidArgs,
            "core.cli.invalidInstallPath",
        ));
    }
    if !has_cli_link(link_path)? {
        return Ok(());
    }

    match std::fs::remove_file(link_path) {
        Ok(()) => return Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {}
        Err(err) => return Err(OchetosError::Io(err.to_string())),
    }

    let quoted_link = shell_single_quote(link_str);
    let shell_cmd = format!(
        "if [ -L {quoted_link} ]; then rm -f {quoted_link}; elif [ -e {quoted_link} ]; then exit 1; fi"
    );
    authorize(&shell_cmd, "core.cli.uninstallFailed")?;
    Ok(())
}

fn authorize(command: &str, key: &str) -> Result<()> {
    let script = format!(
        "do shell script {} with administrator privileges",
        applescript_quote(command)
    );
    let output = CommandRunner.run(
        Path::new("/usr/bin/osascript"),
        &["-e", &script],
        None,
        None,
        Some(Duration::from_secs(120)),
        &CancelToken::new(),
        &noop_log(),
    )?;
    if output.succeeded() {
        return Ok(());
    }
    let stderr = output.error_output;
    if stderr.contains("User canceled") || stderr.contains("(-128)") {
        return Err(OchetosError::Cancelled);
    }
    Err(OchetosError::coded_args(
        ErrorCode::ToolFailed,
        key,
        &[&clean_osascript_error(&stderr)],
    ))
}

fn clean_osascript_error(stderr: &str) -> String {
    let trimmed = stderr.trim();
    if trimmed.is_empty() {
        return l10n::tr("core.cli.adminFailed");
    }
    let msg = trimmed
        .split_once("execution error:")
        .map_or(trimmed, |(_, rest)| rest.trim());
    let msg = match msg.rsplit_once(" (") {
        Some((prefix, code))
            if code.ends_with(')')
                && code[..code.len() - 1]
                    .bytes()
                    .all(|b| b.is_ascii_digit() || b == b'-') =>
        {
            prefix.trim()
        }
        _ => msg,
    };
    if msg.is_empty() {
        l10n::tr("core.cli.adminFailed")
    } else {
        msg.to_string()
    }
}

fn try_unprivileged_symlink(cli_path: &Path, link_path: &Path, parent: &Path) -> Result<bool> {
    if let Err(err) = std::fs::create_dir_all(parent) {
        return if err.kind() == std::io::ErrorKind::PermissionDenied {
            Ok(false)
        } else {
            Err(OchetosError::Io(err.to_string()))
        };
    }
    match std::os::unix::fs::symlink(cli_path, link_path) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => Ok(false),
        Err(err) => Err(err.into()),
    }
}

fn is_safe_install_path(path: &str) -> bool {
    !path.is_empty() && !path.contains(['\0', '\r', '\n'])
}

fn shell_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn applescript_quote(value: &str) -> String {
    let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn install_cli_symlink_preserves_existing_targets() {
        let root = std::env::temp_dir().join(format!("ochetos-cli-link-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let _cleanup = std::mem::DropGuard::new(root.clone(), |dir| {
            let _ = std::fs::remove_dir_all(dir);
        });
        let cli = root.join("O'Brien \"Ochetos\".app").join("ochetos");
        std::fs::create_dir_all(cli.parent().unwrap()).unwrap();
        std::fs::write(&cli, b"stub").unwrap();
        let bin_dir = root.join("bin");
        let link = bin_dir.join("ochetos");

        install_cli_symlink(&cli, &link).unwrap();
        let canonical_cli = dunce::canonicalize(&cli).unwrap();
        assert_eq!(std::fs::read_link(&link).unwrap(), canonical_cli);

        // Second call is idempotent.
        install_cli_symlink(&cli, &link).unwrap();

        // Relative symlink pointing to the same CLI is recognized relative to `link.parent()`.
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink("../O'Brien \"Ochetos\".app/ochetos", &link).unwrap();
        install_cli_symlink(&cli, &link).unwrap();
        assert_eq!(
            std::fs::read_link(&link).unwrap(),
            Path::new("../O'Brien \"Ochetos\".app/ochetos")
        );

        std::fs::remove_file(&link).unwrap();
        let other = root.join("other-ochetos");
        std::os::unix::fs::symlink(&other, &link).unwrap();
        let err = install_cli_symlink(&cli, &link).unwrap_err();
        assert_eq!(err.code(), ErrorCode::InvalidConfig);
        assert_eq!(std::fs::read_link(&link).unwrap(), other);

        // Existing real directory and regular file are rejected rather than replaced.
        let dir_target = root.join("dir-target");
        std::fs::create_dir_all(&dir_target).unwrap();
        let err = install_cli_symlink(&cli, &dir_target).unwrap_err();
        assert_eq!(err.code(), ErrorCode::InvalidConfig);
        assert!(dir_target.is_dir());

        let file_target = root.join("file-target");
        std::fs::write(&file_target, b"custom").unwrap();
        let err = install_cli_symlink(&cli, &file_target).unwrap_err();
        assert_eq!(err.code(), ErrorCode::InvalidConfig);
        assert_eq!(std::fs::read(&file_target).unwrap(), b"custom");
    }

    #[test]
    fn uninstall_cli_symlink_removes_links_and_preserves_regular_files() {
        let root = std::env::temp_dir().join(format!("ochetos-cli-unlink-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let _cleanup = std::mem::DropGuard::new(root.clone(), |dir| {
            let _ = std::fs::remove_dir_all(dir);
        });
        let link = root.join("ochetos");
        std::os::unix::fs::symlink("/nonexistent/ochetos", &link).unwrap();
        uninstall_cli_symlink(&link).unwrap();
        assert!(std::fs::symlink_metadata(&link).is_err());

        // Idempotent when already removed.
        uninstall_cli_symlink(&link).unwrap();

        let file = root.join("regular");
        std::fs::write(&file, b"keep").unwrap();
        let err = uninstall_cli_symlink(&file).unwrap_err();
        assert_eq!(err.code(), ErrorCode::InvalidConfig);
        assert_eq!(std::fs::read(&file).unwrap(), b"keep");
    }
}
