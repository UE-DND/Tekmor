use crate::command_runner::CancelToken;
use crate::error::{OchetosError, Result};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
#[cfg(target_os = "windows")]
use std::time::Duration;

#[cfg(target_os = "macos")]
mod macos;
mod skill;
pub use skill::{
    SKILL_CONTRACT_MD, SKILL_MD, SkillInstallStatus, SkillTarget, bundled_skill_dir,
    default_skill_status, install_skill, require_bundled_skill, skill_install_status,
    skill_target_dir, uninstall_skill, uninstall_skill_if_target,
};
#[cfg(target_os = "windows")]
mod system_path;
#[cfg(target_os = "windows")]
pub use system_path::handle_installer_request;

/// Observed installation status of the `ochetos` CLI on this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CliInstallStatus {
    /// Expected bundled CLI binary was not found alongside the running executable.
    BundledNotFound,
    /// CLI exists in the bundle or build output, but is not yet linked or on `PATH`.
    NotInstalled { bundled: PathBuf },
    /// CLI is installed and resolves to the current bundle/binary.
    Installed { path: PathBuf, target: PathBuf },
    /// A symlink or earlier `PATH` entry points to another target.
    Conflicting { target: PathBuf },
    /// Destination path is occupied by a non-symlink file or directory.
    Occupied { path: PathBuf, is_dir: bool },
}

/// Locates the CLI bundled with the current executable, including Cargo builds.
pub fn cli_executable_path() -> Result<Option<PathBuf>> {
    let current = dunce::canonicalize(std::env::current_exe()?)?;
    let name = if cfg!(target_os = "windows") {
        "ochetos.exe"
    } else {
        "ochetos"
    };
    if current
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case(name))
    {
        return Ok(Some(current));
    }
    let dir = current
        .parent()
        .ok_or_else(|| OchetosError::tr("core.cli.invalidInstallPath"))?;
    #[cfg(target_os = "macos")]
    let candidates = [dir.join(name)];
    #[cfg(target_os = "windows")]
    let candidates = [dir.join("bin").join(name), dir.join(name)];
    for candidate in candidates {
        match std::fs::metadata(&candidate) {
            Ok(meta) if meta.is_file() => return Ok(Some(dunce::canonicalize(candidate)?)),
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
    }
    Ok(None)
}

/// Reports registration and conflicts in the machine-wide command search path.
pub fn cli_install_status() -> Result<CliInstallStatus> {
    let Some(bundled) = cli_executable_path()? else {
        return Ok(CliInstallStatus::BundledNotFound);
    };
    #[cfg(target_os = "macos")]
    {
        macos::status(bundled)
    }
    #[cfg(target_os = "windows")]
    {
        system_path::status(bundled)
    }
}

pub(super) fn resolve_link_target(link_path: &Path, raw: &Path) -> Result<PathBuf> {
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
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(dunce::simplified(&candidate).to_path_buf())
        }
        Err(e) => Err(e.into()),
    }
}

/// A user request bound to the state shown when the action was offered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CliAction {
    /// Enable command lookup without installing the skill.
    InstallCli,
    /// Link the skill and enable CLI lookup only if the user was offered both changes.
    InstallSkill {
        expected: SkillInstallStatus,
        install_cli: bool,
    },
    /// Disable lookup and remove only the managed link included in the confirmation.
    RemoveCli { skill: Option<SkillInstallStatus> },
    /// Remove the specific directory link shown to the user.
    RemoveSkill { expected: SkillInstallStatus },
}

impl CliAction {
    /// Apply dependency changes as the invoking user. Only CLI registration may elevate.
    pub fn apply(self) -> Result<()> {
        match self {
            Self::InstallCli => register_cli().map(|_| ()),
            Self::RemoveSkill { expected } => expected.apply_link(false),
            Self::InstallSkill {
                expected,
                install_cli,
            } => {
                expected.preflight()?;
                let changed = match (install_cli, cli_install_status()?) {
                    (true, CliInstallStatus::NotInstalled { .. }) => register_cli()?,
                    (false, CliInstallStatus::Installed { .. }) => false,
                    _ => return Err(OchetosError::tr("settings.cli.changed")),
                };
                expected.apply_link(true).map_err(|e| {
                    if changed {
                        OchetosError::tr_args("settings.skill.partialInstall", &[&e.to_string()])
                    } else {
                        e
                    }
                })
            }
            Self::RemoveCli { skill } => {
                let CliInstallStatus::Installed { path, .. } = cli_install_status()? else {
                    return Err(OchetosError::tr("settings.cli.changed"));
                };
                if let Some(expected) = &skill {
                    if !matches!(expected, SkillInstallStatus::Installed { .. }) {
                        return Err(OchetosError::tr("core.skill.changed"));
                    }
                    expected.preflight()?;
                }
                #[cfg(target_os = "windows")]
                system_path::change(&path, false)?;
                #[cfg(target_os = "macos")]
                macos::uninstall_cli_symlink(&path)?;
                if let Some(expected) = skill {
                    expected.apply_link(false).map_err(|e| {
                        OchetosError::tr_args("settings.skill.partialRemove", &[&e.to_string()])
                    })?;
                }
                Ok(())
            }
        }
    }
}

fn register_cli() -> Result<bool> {
    let bundled = match cli_install_status()? {
        CliInstallStatus::Installed { .. } => return Ok(false),
        CliInstallStatus::BundledNotFound => {
            return Err(OchetosError::tr("settings.cli.bundledMissing"));
        }
        CliInstallStatus::Occupied { path, is_dir } => {
            return Err(OchetosError::tr_args(
                if is_dir {
                    "settings.cli.occupiedDir"
                } else {
                    "settings.cli.occupiedFile"
                },
                &[&path.display().to_string()],
            ));
        }
        CliInstallStatus::Conflicting { target } => {
            return Err(OchetosError::tr_args(
                "settings.cli.conflicting",
                &[&target.display().to_string()],
            ));
        }
        CliInstallStatus::NotInstalled { bundled } => bundled,
    };
    #[cfg(target_os = "macos")]
    macos::install_cli_symlink(&bundled, std::path::Path::new(macos::MACOS_CLI_LINK_PATH))?;
    #[cfg(target_os = "windows")]
    system_path::change(&bundled, true)?;
    Ok(true)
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
        .ok_or_else(|| OchetosError::Io("signal pipe initialization failed".into()))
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
        .name("ochetos-signal-watch".into())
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
        .map_err(|e| OchetosError::Io(e.to_string()))?;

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
