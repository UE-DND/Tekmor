use crate::command_runner::CancelToken;
use crate::cube_installation::atomic_write_bytes;
use crate::error::{ErrorCode, Result, TekmorError};
#[cfg(target_os = "macos")]
use crate::l10n;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
#[cfg(target_os = "windows")]
use std::time::Duration;
#[cfg(target_os = "macos")]
use uuid::Uuid;

/// Canonical symlink destination for the macOS `tekmor` CLI binary.
#[cfg(target_os = "macos")]
pub const MACOS_CLI_LINK_PATH: &str = "/usr/local/bin/tekmor";

/// Embedded Agent Skill main markdown file (`skills/tekmor/SKILL.md`).
pub const SKILL_MD: &str = include_str!("../../../skills/tekmor/SKILL.md");

/// Embedded Agent Skill CLI contract reference (`skills/tekmor/references/cli-contract.md`).
pub const SKILL_CONTRACT_MD: &str =
    include_str!("../../../skills/tekmor/references/cli-contract.md");

/// Standard user-level installation destinations for the embedded Agent Skill.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SkillTarget {
    Agents,
    Claude,
    Codex,
}

/// Resolves the default directory for `target` under the user's home directory.
pub fn skill_target_dir(target: SkillTarget) -> Result<PathBuf> {
    let base = directories::BaseDirs::new()
        .map(|d| d.home_dir().to_path_buf())
        .ok_or_else(|| TekmorError::coded(ErrorCode::Io, "cli.missingSkillHome"))?;
    let rel = match target {
        SkillTarget::Agents => ".agents/skills/tekmor",
        SkillTarget::Claude => ".claude/skills/tekmor",
        SkillTarget::Codex => ".codex/skills/tekmor",
    };
    Ok(base.join(rel))
}

/// Observed installation status of the `tekmor` CLI on this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CliInstallStatus {
    /// Expected bundled CLI binary was not found alongside the running executable.
    BundledNotFound,
    /// CLI exists in the bundle or build output, but is not yet linked or on `PATH`.
    NotInstalled { bundled: PathBuf },
    /// CLI is installed and resolves to the current bundle/binary.
    Installed { path: PathBuf, target: PathBuf },
    /// Installed symlink or `PATH` entry resolves to a different binary or is broken.
    Outdated {
        link: PathBuf,
        current_target: Option<PathBuf>,
        expected_target: PathBuf,
    },
    /// Destination path is occupied by a non-symlink file or directory.
    Occupied { path: PathBuf, is_dir: bool },
}

/// Observed installation status of the embedded Agent Skill in a target directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SkillInstallStatus {
    /// Neither embedded skill file exists yet.
    NotInstalled { dir: PathBuf },
    /// Both embedded skill files exist and match the current app bundle.
    Installed { dir: PathBuf },
    /// One or both skill files exist with different content or a missing companion file.
    Outdated { dir: PathBuf },
}

/// Locates the `tekmor` CLI binary bundled alongside the running executable (or self if run from CLI).
#[must_use]
pub fn cli_executable_path() -> Option<PathBuf> {
    let current = std::env::current_exe().ok()?;
    let current = dunce::canonicalize(&current).unwrap_or(current);
    let cli_name = if cfg!(target_os = "windows") {
        "tekmor.exe"
    } else {
        "tekmor"
    };
    if current
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case(cli_name))
    {
        return Some(current);
    }
    let dir = current.parent()?;
    #[cfg(target_os = "macos")]
    let candidates = [dir.join("tekmor")];
    #[cfg(target_os = "windows")]
    let candidates = [dir.join("bin").join("tekmor.exe"), dir.join("tekmor.exe")];
    candidates
        .into_iter()
        .find(|candidate| candidate.is_file())
        .map(|candidate| dunce::canonicalize(&candidate).unwrap_or(candidate))
}

#[cfg(target_os = "macos")]
fn resolve_link_target(link_path: &Path, raw: &Path) -> PathBuf {
    let candidate = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        link_path
            .parent()
            .unwrap_or_else(|| Path::new("/"))
            .join(raw)
    };
    dunce::canonicalize(&candidate).unwrap_or(candidate)
}

/// Inspects whether `tekmor` is currently reachable from the system `PATH` (Windows) or symlink (macOS).
#[must_use]
pub fn cli_install_status() -> CliInstallStatus {
    let bundled = cli_executable_path();

    #[cfg(target_os = "macos")]
    {
        let Some(expected_target) = bundled else {
            return CliInstallStatus::BundledNotFound;
        };
        let link = PathBuf::from(MACOS_CLI_LINK_PATH);
        let Ok(meta) = std::fs::symlink_metadata(&link) else {
            return CliInstallStatus::NotInstalled {
                bundled: expected_target,
            };
        };
        if meta.file_type().is_symlink() {
            let raw_target = std::fs::read_link(&link).ok();
            let resolved = raw_target.as_deref().map(|t| resolve_link_target(&link, t));
            if resolved.as_ref() == Some(&expected_target) {
                return CliInstallStatus::Installed {
                    path: link,
                    target: expected_target,
                };
            }
            return CliInstallStatus::Outdated {
                link,
                current_target: resolved.or(raw_target),
                expected_target,
            };
        }
        CliInstallStatus::Occupied {
            is_dir: meta.file_type().is_dir(),
            path: link,
        }
    }

    #[cfg(target_os = "windows")]
    {
        if let Some(found) = find_on_path("tekmor.exe") {
            let target = dunce::canonicalize(&found).unwrap_or_else(|_| found.clone());
            if let Some(expected_target) = bundled
                && target != expected_target
            {
                return CliInstallStatus::Outdated {
                    link: found,
                    current_target: Some(target),
                    expected_target,
                };
            }
            return CliInstallStatus::Installed {
                path: found,
                target,
            };
        }
        bundled.map_or(CliInstallStatus::BundledNotFound, |bundled| {
            CliInstallStatus::NotInstalled { bundled }
        })
    }
}

#[cfg(target_os = "windows")]
fn find_on_path(binary_name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    std::env::split_paths(&path_var)
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(|dir| dir.join(binary_name))
        .find(|candidate| candidate.is_file())
}

/// Inspects whether the embedded Agent Skill files in `dir` are absent, current, or modified.
#[must_use]
pub fn skill_install_status(dir: &Path) -> SkillInstallStatus {
    let skill_file = dir.join("SKILL.md");
    let contract_file = dir.join("references").join("cli-contract.md");
    if !skill_file.exists() && !contract_file.exists() {
        return SkillInstallStatus::NotInstalled {
            dir: dir.to_path_buf(),
        };
    }
    let skill_matches = std::fs::read(&skill_file).is_ok_and(|bytes| bytes == SKILL_MD.as_bytes());
    let contract_matches =
        std::fs::read(&contract_file).is_ok_and(|bytes| bytes == SKILL_CONTRACT_MD.as_bytes());
    if skill_matches && contract_matches {
        SkillInstallStatus::Installed {
            dir: dir.to_path_buf(),
        }
    } else {
        SkillInstallStatus::Outdated {
            dir: dir.to_path_buf(),
        }
    }
}

/// Writes the embedded Agent Skill (`SKILL.md` and `references/cli-contract.md`) into `dir`.
pub fn install_skill(dir: &Path, force: bool) -> Result<Vec<PathBuf>> {
    let skill_file = dir.join("SKILL.md");
    let contract_file = dir.join("references").join("cli-contract.md");
    if !force && (skill_file.exists() || contract_file.exists()) {
        return Err(TekmorError::coded_args(
            ErrorCode::InvalidConfig,
            "core.skill.alreadyExists",
            &[&dir.display().to_string()],
        ));
    }
    atomic_write_bytes(&skill_file, SKILL_MD.as_bytes())?;
    atomic_write_bytes(&contract_file, SKILL_CONTRACT_MD.as_bytes())?;
    Ok(vec![skill_file, contract_file])
}

/// Removes the embedded Agent Skill files (`SKILL.md` and `references/cli-contract.md`) from
/// `dir`, pruning empty `references` and `dir` directories while preserving unrelated files.
///
/// Returns `Ok(true)` if any managed file was removed, or `Ok(false)` if none existed.
pub fn uninstall_skill(dir: &Path) -> Result<bool> {
    let dir_meta = match std::fs::symlink_metadata(dir) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(TekmorError::Io(err.to_string())),
    };
    if dir_meta.file_type().is_symlink() {
        return Err(TekmorError::coded_args(
            ErrorCode::InvalidConfig,
            "core.skill.targetIsSymlink",
            &[&dir.display().to_string()],
        ));
    }
    if !dir_meta.is_dir() {
        return Err(TekmorError::coded_args(
            ErrorCode::InvalidConfig,
            "core.cli.targetOccupied",
            &[&dir.display().to_string()],
        ));
    }

    let mut removed = remove_managed_file(&dir.join("SKILL.md"))?;
    let refs_dir = dir.join("references");
    match std::fs::symlink_metadata(&refs_dir) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(TekmorError::coded_args(
                ErrorCode::InvalidConfig,
                "core.skill.targetIsSymlink",
                &[&refs_dir.display().to_string()],
            ));
        }
        Ok(meta) if meta.is_dir() => {
            removed |= remove_managed_file(&refs_dir.join("cli-contract.md"))?;
            remove_dir_if_empty(&refs_dir)?;
        }
        Ok(_) => {
            return Err(TekmorError::coded_args(
                ErrorCode::InvalidConfig,
                "core.cli.targetOccupied",
                &[&refs_dir.display().to_string()],
            ));
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(TekmorError::Io(err.to_string())),
    }

    remove_dir_if_empty(dir)?;
    Ok(removed)
}

fn remove_managed_file(path: &Path) -> Result<bool> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(TekmorError::Io(err.to_string())),
    };
    if meta.is_dir() {
        return Err(TekmorError::coded_args(
            ErrorCode::InvalidConfig,
            "core.cli.targetIsDirectory",
            &[&path.display().to_string()],
        ));
    }
    std::fs::remove_file(path)?;
    Ok(true)
}

fn remove_dir_if_empty(dir: &Path) -> Result<()> {
    match std::fs::remove_dir(dir) {
        Ok(()) => Ok(()),
        Err(err)
            if matches!(
                err.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::DirectoryNotEmpty
            ) =>
        {
            Ok(())
        }
        Err(err) => Err(TekmorError::Io(err.to_string())),
    }
}

/// Creates or updates the macOS CLI symlink, trying unprivileged atomic swap first and falling
/// back to `osascript` administrator privileges. Returns `Ok(None)` when the user cancels.
#[cfg(target_os = "macos")]
pub fn install_cli_symlink(cli_path: &Path, link_path: &Path) -> Result<Option<PathBuf>> {
    let cli_str = cli_path
        .to_str()
        .ok_or_else(|| TekmorError::coded(ErrorCode::InvalidArgs, "core.cli.invalidInstallPath"))?;
    let link_str = link_path
        .to_str()
        .ok_or_else(|| TekmorError::coded(ErrorCode::InvalidArgs, "core.cli.invalidInstallPath"))?;
    if !is_safe_install_path(cli_str) || !is_safe_install_path(link_str) {
        return Err(TekmorError::coded(
            ErrorCode::InvalidArgs,
            "core.cli.invalidInstallPath",
        ));
    }
    let parent = link_path
        .parent()
        .ok_or_else(|| TekmorError::coded(ErrorCode::InvalidArgs, "core.cli.invalidInstallPath"))?;
    let canonical_cli = dunce::canonicalize(cli_path).unwrap_or_else(|_| cli_path.to_path_buf());

    if std::fs::read_link(link_path)
        .is_ok_and(|t| resolve_link_target(link_path, &t) == canonical_cli)
    {
        return Ok(Some(link_path.to_path_buf()));
    }

    if try_unprivileged_symlink(&canonical_cli, link_path, parent)? {
        return Ok(Some(link_path.to_path_buf()));
    }

    let tmp_name = format!(".tekmor-link-{}", Uuid::new_v4());
    let tmp_link = parent.join(tmp_name);
    let tmp_str = tmp_link
        .to_str()
        .ok_or_else(|| TekmorError::coded(ErrorCode::InvalidArgs, "core.cli.invalidInstallPath"))?;
    let quoted_tmp = shell_single_quote(tmp_str);
    let shell_cmd = format!(
        "mkdir -p {} && ln -s {} {} && (mv -f {} {} || {{ rm -f {}; exit 1; }})",
        shell_single_quote(parent.to_str().ok_or_else(|| TekmorError::coded(
            ErrorCode::InvalidArgs,
            "core.cli.invalidInstallPath"
        ))?),
        shell_single_quote(canonical_cli.to_str().ok_or_else(|| TekmorError::coded(
            ErrorCode::InvalidArgs,
            "core.cli.invalidInstallPath"
        ))?),
        quoted_tmp,
        quoted_tmp,
        shell_single_quote(link_str),
        quoted_tmp,
    );
    let script = format!(
        "do shell script {} with administrator privileges",
        applescript_quote(&shell_cmd)
    );
    let output = std::process::Command::new("/usr/bin/osascript")
        .args(["-e", &script])
        .output()?;
    if output.status.success() {
        return Ok(Some(link_path.to_path_buf()));
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    if stderr.contains("User canceled") || stderr.contains("(-128)") {
        return Ok(None);
    }
    Err(TekmorError::coded_args(
        ErrorCode::ToolFailed,
        "core.cli.installFailed",
        &[&clean_osascript_error(&stderr)],
    ))
}

/// Removes the macOS CLI symlink if present, refusing to delete non-symlink files or directories.
///
/// Tries unprivileged removal first and falls back to `osascript` administrator privileges.
/// Returns `Ok(None)` when the user cancels authorization.
#[cfg(target_os = "macos")]
pub fn uninstall_cli_symlink(link_path: &Path) -> Result<Option<PathBuf>> {
    let link_str = link_path
        .to_str()
        .ok_or_else(|| TekmorError::coded(ErrorCode::InvalidArgs, "core.cli.invalidInstallPath"))?;
    if !is_safe_install_path(link_str) {
        return Err(TekmorError::coded(
            ErrorCode::InvalidArgs,
            "core.cli.invalidInstallPath",
        ));
    }
    match std::fs::symlink_metadata(link_path) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Some(link_path.to_path_buf()));
        }
        Err(err) => return Err(TekmorError::Io(err.to_string())),
        Ok(meta) if !meta.file_type().is_symlink() => {
            let key = if meta.file_type().is_dir() {
                "core.cli.targetIsDirectory"
            } else {
                "core.cli.targetOccupied"
            };
            return Err(TekmorError::coded_args(
                ErrorCode::InvalidConfig,
                key,
                &[&link_path.display().to_string()],
            ));
        }
        Ok(_) => {}
    }

    match std::fs::remove_file(link_path) {
        Ok(()) => return Ok(Some(link_path.to_path_buf())),
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {}
        Err(err) => return Err(TekmorError::Io(err.to_string())),
    }

    let quoted_link = shell_single_quote(link_str);
    let shell_cmd = format!(
        "if [ -L {quoted_link} ]; then rm -f {quoted_link}; elif [ -e {quoted_link} ]; then exit 1; fi"
    );
    let script = format!(
        "do shell script {} with administrator privileges",
        applescript_quote(&shell_cmd)
    );
    let output = std::process::Command::new("/usr/bin/osascript")
        .args(["-e", &script])
        .output()?;
    if output.status.success() {
        return Ok(Some(link_path.to_path_buf()));
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    if stderr.contains("User canceled") || stderr.contains("(-128)") {
        return Ok(None);
    }
    Err(TekmorError::coded_args(
        ErrorCode::ToolFailed,
        "core.cli.uninstallFailed",
        &[&clean_osascript_error(&stderr)],
    ))
}

#[cfg(target_os = "macos")]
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

#[cfg(target_os = "macos")]
fn try_unprivileged_symlink(cli_path: &Path, link_path: &Path, parent: &Path) -> Result<bool> {
    if !parent.exists()
        && let Err(err) = std::fs::create_dir_all(parent)
    {
        return if err.kind() == std::io::ErrorKind::PermissionDenied {
            Ok(false)
        } else {
            Err(TekmorError::Io(err.to_string()))
        };
    }
    if let Ok(meta) = std::fs::symlink_metadata(link_path)
        && !meta.file_type().is_symlink()
    {
        let key = if meta.file_type().is_dir() {
            "core.cli.targetIsDirectory"
        } else {
            "core.cli.targetOccupied"
        };
        return Err(TekmorError::coded_args(
            ErrorCode::InvalidConfig,
            key,
            &[&link_path.display().to_string()],
        ));
    }

    let tmp_link = parent.join(format!(".tekmor-link-{}", Uuid::new_v4()));
    match std::os::unix::fs::symlink(cli_path, &tmp_link) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => return Ok(false),
        Err(err) => return Err(TekmorError::Io(err.to_string())),
    }
    let cleanup = std::mem::DropGuard::new(&tmp_link, |path| {
        let _ = std::fs::remove_file(path);
    });
    match std::fs::rename(&tmp_link, link_path) {
        Ok(()) => {
            std::mem::DropGuard::dismiss(cleanup);
            Ok(true)
        }
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => Ok(false),
        Err(err) => Err(TekmorError::Io(err.to_string())),
    }
}

#[cfg(target_os = "macos")]
fn is_safe_install_path(path: &str) -> bool {
    !path.is_empty() && !path.contains(['\0', '\r', '\n'])
}

#[cfg(target_os = "macos")]
fn shell_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[cfg(target_os = "macos")]
fn applescript_quote(value: &str) -> String {
    let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

static INTERRUPT_REQUESTED: AtomicBool = AtomicBool::new(false);
static ACTIVE_CANCEL: OnceLock<Mutex<Option<CancelToken>>> = OnceLock::new();
static HANDLER_ACTIVE: AtomicBool = AtomicBool::new(false);

fn active_cancel_slot() -> &'static Mutex<Option<CancelToken>> {
    ACTIVE_CANCEL.get_or_init(|| Mutex::new(None))
}

#[cfg(target_os = "macos")]
static SIGNAL_PIPE: OnceLock<[libc::c_int; 2]> = OnceLock::new();

#[cfg(target_os = "macos")]
fn signal_pipe() -> Result<[libc::c_int; 2]> {
    if let Some(&fds) = SIGNAL_PIPE.get() {
        return Ok(fds);
    }
    let mut fds = [0 as libc::c_int; 2];
    // SAFETY: `fds` is a valid 2-element buffer; non-blocking + close-on-exec are set immediately.
    unsafe {
        if libc::pipe(fds.as_mut_ptr()) != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        for fd in fds {
            let flags = libc::fcntl(fd, libc::F_GETFL);
            if flags >= 0 {
                libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
            }
            let fd_flags = libc::fcntl(fd, libc::F_GETFD);
            if fd_flags >= 0 {
                libc::fcntl(fd, libc::F_SETFD, fd_flags | libc::FD_CLOEXEC);
            }
        }
    }
    if SIGNAL_PIPE.set(fds).is_ok() {
        return Ok(fds);
    }
    // Another thread initialized `SIGNAL_PIPE` concurrently; close our duplicate descriptors.
    // SAFETY: `fds` are freshly created descriptors owned solely by this branch.
    unsafe {
        let _ = libc::close(fds[0]);
        let _ = libc::close(fds[1]);
    }
    SIGNAL_PIPE
        .get()
        .copied()
        .ok_or_else(|| TekmorError::Io("signal pipe initialization failed".into()))
}

#[cfg(target_os = "macos")]
fn wake_signal_watcher(fds: [libc::c_int; 2]) {
    let byte = [1u8];
    // SAFETY: Non-blocking 1-byte write to the process-lifetime self-pipe.
    unsafe {
        let _ = libc::write(fds[1], byte.as_ptr().cast(), 1);
    }
}

#[cfg(target_os = "macos")]
fn drain_signal_pipe(read_fd: libc::c_int) {
    let mut buf = [0u8; 64];
    // SAFETY: Non-blocking drain of the process-lifetime self-pipe.
    unsafe { while libc::read(read_fd, buf.as_mut_ptr().cast(), buf.len()) > 0 {} }
}

/// Scope guard keeping the process interrupt handler attached to one [`CancelToken`].
pub struct CancelGuard {
    done: std::sync::Arc<AtomicBool>,
    watcher: Option<std::thread::JoinHandle<()>>,
}

impl Drop for CancelGuard {
    fn drop(&mut self) {
        self.done.store(true, Ordering::Release);
        *active_cancel_slot()
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        restore_os_interrupt_handler();
        #[cfg(target_os = "macos")]
        if let Ok(fds) = signal_pipe() {
            wake_signal_watcher(fds);
        }
        if let Some(handle) = self.watcher.take() {
            #[cfg(target_os = "windows")]
            handle.thread().unpark();
            let _ = handle.join();
        }
    }
}

/// Connects process interrupt signals (`SIGINT`/`SIGTERM` on macOS, Ctrl-C on Windows) to `cancel`.
///
/// The first signal triggers cooperative cancellation and restores default OS handling so a
/// second signal always terminates a stuck process.
pub fn install_cancel_handler(cancel: CancelToken) -> Result<CancelGuard> {
    INTERRUPT_REQUESTED.store(false, Ordering::Release);
    *active_cancel_slot()
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(cancel);
    #[cfg(target_os = "macos")]
    let pipe = {
        let fds = signal_pipe()?;
        drain_signal_pipe(fds[0]);
        fds
    };
    register_os_interrupt_handler()?;

    let done = std::sync::Arc::new(AtomicBool::new(false));
    let done_clone = done.clone();
    let watcher = std::thread::Builder::new()
        .name("tekmor-signal-watch".into())
        .spawn(move || {
            while !done_clone.load(Ordering::Acquire) {
                #[cfg(target_os = "macos")]
                {
                    let mut pfd = libc::pollfd {
                        fd: pipe[0],
                        events: libc::POLLIN,
                        revents: 0,
                    };
                    // SAFETY: `pfd` points to a valid stack `pollfd` for the live self-pipe.
                    unsafe {
                        let _ = libc::poll(&raw mut pfd, 1, -1);
                    }
                    drain_signal_pipe(pipe[0]);
                }
                #[cfg(target_os = "windows")]
                {
                    std::thread::park_timeout(Duration::from_millis(50));
                }

                if INTERRUPT_REQUESTED.swap(false, Ordering::AcqRel) {
                    restore_os_interrupt_handler();
                    let token = active_cancel_slot()
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .take();
                    if let Some(token) = token {
                        token.cancel();
                    }
                    break;
                }
            }
        })
        .map_err(|e| TekmorError::Io(e.to_string()))?;

    Ok(CancelGuard {
        done,
        watcher: Some(watcher),
    })
}

#[cfg(target_os = "macos")]
fn register_os_interrupt_handler() -> Result<()> {
    extern "C" fn handle_signal(_: libc::c_int) {
        // Only perform async-signal-safe atomic store and non-blocking write to the pre-initialized self-pipe.
        INTERRUPT_REQUESTED.store(true, Ordering::Release);
        if let Some(&fds) = SIGNAL_PIPE.get() {
            wake_signal_watcher(fds);
        }
    }

    if HANDLER_ACTIVE.swap(true, Ordering::AcqRel) {
        return Ok(());
    }
    for sig in [libc::SIGINT, libc::SIGTERM] {
        // SAFETY: `sigaction` struct is zero-initialized and installs an async-signal-safe handler.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = handle_signal as *const () as libc::sighandler_t;
            libc::sigemptyset(&raw mut action.sa_mask);
            action.sa_flags = 0;
            if libc::sigaction(sig, &raw const action, std::ptr::null_mut()) != 0 {
                HANDLER_ACTIVE.store(false, Ordering::Release);
                return Err(std::io::Error::last_os_error().into());
            }
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn restore_os_interrupt_handler() {
    if !HANDLER_ACTIVE.swap(false, Ordering::AcqRel) {
        return;
    }
    for sig in [libc::SIGINT, libc::SIGTERM] {
        // SAFETY: Restores standard OS default termination semantics.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = libc::SIG_DFL;
            libc::sigemptyset(&raw mut action.sa_mask);
            action.sa_flags = 0;
            let _ = libc::sigaction(sig, &raw const action, std::ptr::null_mut());
        }
    }
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn handle_ctrl(ctrl_type: u32) -> i32 {
    use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT, CTRL_CLOSE_EVENT};
    if matches!(
        ctrl_type,
        CTRL_C_EVENT | CTRL_BREAK_EVENT | CTRL_CLOSE_EVENT
    ) {
        INTERRUPT_REQUESTED.store(true, Ordering::Release);
        1
    } else {
        0
    }
}

#[cfg(target_os = "windows")]
fn register_os_interrupt_handler() -> Result<()> {
    use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
    if HANDLER_ACTIVE.swap(true, Ordering::AcqRel) {
        return Ok(());
    }
    // SAFETY: Registers a static extern "system" callback that only performs an atomic store.
    let ok = unsafe { SetConsoleCtrlHandler(Some(handle_ctrl), 1) };
    if ok == 0 {
        HANDLER_ACTIVE.store(false, Ordering::Release);
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn restore_os_interrupt_handler() {
    use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
    if !HANDLER_ACTIVE.swap(false, Ordering::AcqRel) {
        return;
    }
    // SAFETY: Unregisters the exact callback previously installed by `register_os_interrupt_handler`.
    unsafe {
        let _ = SetConsoleCtrlHandler(Some(handle_ctrl), 0);
    }
}

/// Reads one line from stdin while cooperating with `cancel`.
///
/// Returns `Ok(None)` when cancelled or on EOF before any bytes are read.
pub fn read_line_cancellable(cancel: &CancelToken) -> Result<Option<String>> {
    #[cfg(target_os = "macos")]
    {
        let mut buf = Vec::new();
        let mut byte = 0u8;
        loop {
            if cancel.is_cancelled() {
                return Ok(None);
            }
            let mut pfd = libc::pollfd {
                fd: libc::STDIN_FILENO,
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: Polls stdin with a short timeout so cancellation exits promptly.
            let ready = unsafe { libc::poll(&raw mut pfd, 1, 50) };
            if ready < 0 {
                let err = std::io::Error::last_os_error();
                if err.kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(err.into());
            }
            if ready == 0 {
                continue;
            }
            // SAFETY: `byte` is a valid 1-byte buffer and stdin is readable.
            let n = unsafe { libc::read(libc::STDIN_FILENO, (&raw mut byte).cast(), 1) };
            if n < 0 {
                let err = std::io::Error::last_os_error();
                if err.kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(err.into());
            }
            if n == 0 {
                break;
            }
            buf.push(byte);
            if byte == b'\n' {
                break;
            }
        }
        if buf.is_empty() {
            Ok(None)
        } else {
            Ok(Some(String::from_utf8_lossy_owned(buf)))
        }
    }

    #[cfg(target_os = "windows")]
    {
        if cancel.is_cancelled() {
            return Ok(None);
        }
        let mut line = String::new();
        let n = std::io::stdin().read_line(&mut line)?;
        if cancel.is_cancelled() || n == 0 {
            Ok(None)
        } else {
            Ok(Some(line))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn install_cli_symlink_handles_special_paths_relative_links_and_directories() {
        let root = std::env::temp_dir().join(format!("tekmor-cli-link-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let _cleanup = std::mem::DropGuard::new(root.clone(), |dir| {
            let _ = std::fs::remove_dir_all(dir);
        });
        let cli = root.join("O'Brien \"Tekmor\".app").join("tekmor");
        std::fs::create_dir_all(cli.parent().unwrap()).unwrap();
        std::fs::write(&cli, b"stub").unwrap();
        let bin_dir = root.join("bin");
        let link = bin_dir.join("tekmor");

        assert_eq!(
            install_cli_symlink(&cli, &link).unwrap().as_deref(),
            Some(link.as_path())
        );
        let canonical_cli = dunce::canonicalize(&cli).unwrap();
        assert_eq!(std::fs::read_link(&link).unwrap(), canonical_cli);

        // Second call is idempotent.
        assert_eq!(
            install_cli_symlink(&cli, &link).unwrap().as_deref(),
            Some(link.as_path())
        );

        // Relative symlink pointing to the same CLI is recognized relative to `link.parent()`.
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink("../O'Brien \"Tekmor\".app/tekmor", &link).unwrap();
        assert_eq!(
            install_cli_symlink(&cli, &link).unwrap().as_deref(),
            Some(link.as_path())
        );
        assert_eq!(
            std::fs::read_link(&link).unwrap(),
            Path::new("../O'Brien \"Tekmor\".app/tekmor")
        );

        // Replacing an outdated symlink succeeds atomically without losing the path.
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink("/nonexistent/old-tekmor", &link).unwrap();
        assert_eq!(
            install_cli_symlink(&cli, &link).unwrap().as_deref(),
            Some(link.as_path())
        );
        assert_eq!(std::fs::read_link(&link).unwrap(), canonical_cli);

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
    fn skill_install_status_tracks_absent_current_and_modified_files() {
        let root = std::env::temp_dir().join(format!("tekmor-skill-{}", uuid::Uuid::new_v4()));
        let _cleanup = std::mem::DropGuard::new(root.clone(), |dir| {
            let _ = std::fs::remove_dir_all(dir);
        });
        assert_eq!(
            skill_install_status(&root),
            SkillInstallStatus::NotInstalled { dir: root.clone() }
        );
        install_skill(&root, false).unwrap();
        assert_eq!(
            skill_install_status(&root),
            SkillInstallStatus::Installed { dir: root.clone() }
        );
        std::fs::write(root.join("SKILL.md"), b"custom").unwrap();
        assert_eq!(
            skill_install_status(&root),
            SkillInstallStatus::Outdated { dir: root }
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn uninstall_cli_symlink_removes_links_and_preserves_regular_files() {
        let root = std::env::temp_dir().join(format!("tekmor-cli-unlink-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let _cleanup = std::mem::DropGuard::new(root.clone(), |dir| {
            let _ = std::fs::remove_dir_all(dir);
        });
        let link = root.join("tekmor");
        std::os::unix::fs::symlink("/nonexistent/tekmor", &link).unwrap();
        assert_eq!(
            uninstall_cli_symlink(&link).unwrap().as_deref(),
            Some(link.as_path())
        );
        assert!(std::fs::symlink_metadata(&link).is_err());

        // Idempotent when already removed.
        assert_eq!(
            uninstall_cli_symlink(&link).unwrap().as_deref(),
            Some(link.as_path())
        );

        let file = root.join("regular");
        std::fs::write(&file, b"keep").unwrap();
        let err = uninstall_cli_symlink(&file).unwrap_err();
        assert_eq!(err.code(), ErrorCode::InvalidConfig);
        assert_eq!(std::fs::read(&file).unwrap(), b"keep");
    }

    #[test]
    fn uninstall_skill_removes_managed_files_prunes_empty_dirs_and_keeps_custom_files() {
        let root = std::env::temp_dir().join(format!("tekmor-skill-rm-{}", uuid::Uuid::new_v4()));
        let _cleanup = std::mem::DropGuard::new(root.clone(), |dir| {
            let _ = std::fs::remove_dir_all(dir);
        });
        assert!(!uninstall_skill(&root).unwrap());

        install_skill(&root, false).unwrap();
        assert!(uninstall_skill(&root).unwrap());
        assert!(!root.exists());

        install_skill(&root, false).unwrap();
        let custom = root.join("notes.md");
        std::fs::write(&custom, b"user").unwrap();
        assert!(uninstall_skill(&root).unwrap());
        assert!(!root.join("SKILL.md").exists());
        assert!(!root.join("references").exists());
        assert_eq!(std::fs::read(&custom).unwrap(), b"user");

        #[cfg(target_os = "macos")]
        {
            let link_dir = root.join("linked-skill");
            let real_dir = root.join("real-skill");
            install_skill(&real_dir, false).unwrap();
            std::os::unix::fs::symlink(&real_dir, &link_dir).unwrap();
            let err = uninstall_skill(&link_dir).unwrap_err();
            assert_eq!(err.code(), ErrorCode::InvalidConfig);
            assert!(real_dir.join("SKILL.md").is_file());
        }
    }
}
