use crate::error::{CommandResult, OchetosError, Result};
use crate::l10n;
use std::collections::{HashMap, VecDeque};
use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Streaming log sink invoked line-by-line (or every 16 KiB) as a subprocess produces output.
pub type ToolLog = Arc<dyn Fn(&str) + Send + Sync>;

/// Returns a no-op [`ToolLog`].
#[must_use]
pub fn noop_log() -> ToolLog {
    Arc::new(|_| {})
}

#[derive(Default)]
struct CancelInner {
    cancelled: AtomicBool,
    hooks: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
}

/// Thread-safe cooperative cancellation token propagated across workflows and subprocesses.
#[derive(Clone, Default)]
pub struct CancelToken {
    inner: Arc<CancelInner>,
}

impl std::fmt::Debug for CancelToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CancelToken")
            .field("cancelled", &self.is_cancelled())
            .finish()
    }
}

impl CancelToken {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.inner.cancelled.load(Ordering::Acquire)
    }

    pub fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            Err(OchetosError::Cancelled)
        } else {
            Ok(())
        }
    }

    /// Cancels this token and immediately fires all registered abort hooks.
    pub fn cancel(&self) {
        self.inner.cancelled.store(true, Ordering::Release);
        let hooks = {
            let mut guard = self
                .inner
                .hooks
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            std::mem::take(&mut *guard)
        };
        for hook in hooks {
            hook();
        }
    }

    /// Run a one-shot abort hook immediately if cancellation has already happened.
    pub(crate) fn register_hook(&self, hook: impl FnOnce() + Send + 'static) {
        let mut guard = self
            .inner
            .hooks
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if self.is_cancelled() {
            drop(guard);
            hook();
        } else {
            guard.push(Box::new(hook));
        }
    }
}

/// Runs external tools in isolated process groups/jobs with streaming logs, timeouts, and cancel.
#[derive(Clone, Debug, Default)]
pub struct CommandRunner;

impl CommandRunner {
    #[must_use]
    pub const fn new() -> Self {
        Self
    }

    /// Executes `executable` with `arguments` in `directory` and optional `environment`.
    #[expect(clippy::too_many_arguments)]
    pub fn run(
        &self,
        executable: &Path,
        arguments: &[&str],
        directory: Option<&Path>,
        environment: Option<&HashMap<String, String>>,
        timeout: Option<Duration>,
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<CommandResult> {
        self.run_split(
            executable,
            arguments,
            directory,
            environment,
            timeout,
            cancel,
            log,
            log,
        )
    }

    /// Executes `executable` with distinct streaming callbacks for `stdout` and `stderr`.
    #[expect(clippy::too_many_arguments)]
    pub fn run_split(
        &self,
        executable: &Path,
        arguments: &[&str],
        directory: Option<&Path>,
        environment: Option<&HashMap<String, String>>,
        timeout: Option<Duration>,
        cancel: &CancelToken,
        stdout_log: &ToolLog,
        stderr_log: &ToolLog,
    ) -> Result<CommandResult> {
        cancel.check()?;

        let mut cmd = Command::new(executable);
        cmd.args(arguments)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        if let Some(dir) = directory {
            cmd.current_dir(dir);
        }

        cmd.env_clear();
        if let Some(env_map) = environment {
            cmd.envs(env_map);
        } else {
            #[cfg(target_os = "macos")]
            cmd.env("PATH", "/usr/bin:/bin");
            #[cfg(target_os = "windows")]
            for key in [
                "SystemRoot",
                "WINDIR",
                "COMSPEC",
                "PATH",
                "PATHEXT",
                "TEMP",
                "TMP",
            ] {
                if let Some(value) = std::env::var_os(key) {
                    cmd.env(key, value);
                }
            }
            cmd.env("LC_ALL", "C");
        }

        configure_platform_command(&mut cmd);

        let mut child = cmd.spawn().map_err(|e| OchetosError::Io(e.to_string()))?;
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        let guard = match ProcessGuard::attach(&child) {
            Ok(guard) => guard,
            Err(error) => {
                // The process has already started but has no cancellation guard yet.
                let _ = child.kill();
                child.wait()?;
                return Err(error);
            }
        };
        let exit_signal = Arc::new((Mutex::new(false), Condvar::new()));

        {
            let guard = guard.clone();
            cancel.register_hook(move || guard.terminate_tree());
        }

        let timed_out = Arc::new(AtomicBool::new(false));
        if let Some(limit) = timeout {
            let guard = guard.clone();
            let exit_signal = exit_signal.clone();
            let timed_out = timed_out.clone();
            let cancel_clone = cancel.clone();
            let start = Instant::now();
            std::thread::spawn(move || {
                let (lock, cvar) = &*exit_signal;
                let (finished, _) = cvar
                    .wait_timeout_while(
                        lock.lock().unwrap_or_else(PoisonError::into_inner),
                        limit.saturating_sub(start.elapsed()),
                        |done| !*done && !cancel_clone.is_cancelled(),
                    )
                    .unwrap_or_else(PoisonError::into_inner);
                if !*finished && !cancel_clone.is_cancelled() {
                    timed_out.store(true, Ordering::Release);
                    guard.terminate_tree();
                }
            });
        }

        let stdout_thread = std::thread::spawn({
            let log = stdout_log.clone();
            move || drain_pipe(stdout, &log)
        });
        let stderr_thread = std::thread::spawn({
            let log = stderr_log.clone();
            move || drain_pipe(stderr, &log)
        });

        let status = child.wait();
        if status.is_err() {
            guard.terminate_tree();
        }
        // Closing the Windows job also releases inherited pipe handles. On macOS the
        // process group can outlive its leader, so retain cancellation through EOF.
        #[cfg(target_os = "windows")]
        guard.mark_exited();
        let stdout = stdout_thread.join();
        let stderr = stderr_thread.join();
        #[cfg(target_os = "macos")]
        guard.mark_exited();
        {
            let (lock, cvar) = &*exit_signal;
            let mut finished = lock.lock().unwrap_or_else(PoisonError::into_inner);
            *finished = true;
            drop(finished);
            cvar.notify_all();
        }

        cancel.check()?;
        let status = status?;
        let out_text = stdout.map_err(|_| OchetosError::tr("core.command.pipe"))??;
        let err_text = stderr.map_err(|_| OchetosError::tr("core.command.pipe"))??;

        let result = CommandResult {
            status: exit_code_from_status(status),
            output: out_text,
            error_output: err_text,
        };

        cancel.check()?;
        if timed_out.load(Ordering::Acquire) {
            return Err(OchetosError::Timeout {
                message: l10n::tr("core.command.timeout"),
                result: Some(result),
            });
        }

        Ok(result)
    }
}

fn drain_pipe(pipe: Option<impl Read>, log: &ToolLog) -> Result<String> {
    const CAPTURE_LIMIT: usize = 4 * 1024 * 1024;
    let Some(mut reader) = pipe else {
        return Err(OchetosError::tr("core.command.pipe"));
    };
    let mut buf = [0u8; 8192];
    let mut captured = VecDeque::new();
    let mut clipped = false;
    let mut pending: Vec<u8> = Vec::new();

    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                let slice = &buf[..n];
                let excess = (captured.len() + n).saturating_sub(CAPTURE_LIMIT);
                if excess > 0 {
                    captured.drain(..excess);
                    clipped = true;
                }
                captured.extend(slice.iter().copied());
                pending.extend_from_slice(slice);
                if let Some(end) = pending.iter().rposition(|&b| b == b'\n' || b == b'\r') {
                    log(&String::from_utf8_lossy(&pending[..=end]));
                    pending.drain(..=end);
                } else if pending.len() > 16384 {
                    let end = crate::complete_utf8_len(&pending);
                    log(&String::from_utf8_lossy(&pending[..end]));
                    pending.drain(..end);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e.into()),
        }
    }
    if !pending.is_empty() {
        log(&String::from_utf8_lossy(&pending));
    }
    if clipped {
        while captured.front().is_some_and(|byte| byte & 0xc0 == 0x80) {
            captured.pop_front();
        }
    }
    Ok(String::from_utf8_lossy_owned(captured.into()))
}

#[cfg(target_os = "macos")]
fn configure_platform_command(cmd: &mut Command) {
    use std::os::unix::process::CommandExt;
    cmd.process_group(0);
}

#[cfg(target_os = "windows")]
fn configure_platform_command(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

fn exit_code_from_status(status: std::process::ExitStatus) -> i32 {
    if let Some(code) = status.code() {
        return code;
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(sig) = status.signal() {
            return 128 + sig;
        }
    }
    1
}

#[cfg(target_os = "macos")]
#[derive(Clone)]
struct ProcessGuard {
    pid: Arc<Mutex<Option<u32>>>,
}

#[cfg(target_os = "macos")]
impl ProcessGuard {
    #[expect(clippy::unnecessary_wraps, reason = "matches Windows signature")]
    fn attach(child: &Child) -> Result<Self> {
        Ok(Self {
            pid: Arc::new(Mutex::new(Some(child.id()))),
        })
    }

    fn mark_exited(&self) {
        *self.pid.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    fn terminate_tree(&self) {
        let group = self.pid.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(pid) = *group else {
            return;
        };
        let process_group_id = -(pid as libc::pid_t);
        // SAFETY: `process_group_id` is negative of a live child process group created via `process_group(0)`.
        unsafe {
            libc::kill(process_group_id, libc::SIGTERM);
        }
        drop(group);
        let pid_ref = self.pid.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(1));
            let group = pid_ref.lock().unwrap_or_else(PoisonError::into_inner);
            if *group == Some(pid) {
                // SAFETY: The same isolated process group is still being monitored.
                // Hold the lock through the signal to serialize with mark_exited.
                unsafe {
                    libc::kill(process_group_id, libc::SIGKILL);
                }
            }
        });
    }
}

#[cfg(target_os = "windows")]
#[derive(Clone)]
struct ProcessGuard {
    job: Arc<Mutex<Option<JobHandle>>>,
}

#[cfg(target_os = "windows")]
struct JobHandle(windows_sys::Win32::Foundation::HANDLE);

#[cfg(target_os = "windows")]
unsafe impl Send for JobHandle {}
#[cfg(target_os = "windows")]
unsafe impl Sync for JobHandle {}

#[cfg(target_os = "windows")]
impl Drop for JobHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(self.0);
            }
        }
    }
}

#[cfg(target_os = "windows")]
impl ProcessGuard {
    fn attach(child: &Child) -> Result<Self> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        };
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return Err(std::io::Error::last_os_error().into());
            }
            let job = JobHandle(job);
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&raw const info).cast(),
                std::mem::size_of_val(&info) as u32,
            ) == 0
                || AssignProcessToJobObject(job.0, child.as_raw_handle().cast()) == 0
            {
                return Err(std::io::Error::last_os_error().into());
            }
            Ok(Self {
                job: Arc::new(Mutex::new(Some(job))),
            })
        }
    }

    fn mark_exited(&self) {
        *self.job.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    fn terminate_tree(&self) {
        let guard = self.job.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(ref handle) = *guard {
            unsafe {
                windows_sys::Win32::System::JobObjects::TerminateJobObject(handle.0, 137);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pipe_preserves_split_unicode_and_a_character_aligned_capture_tail() {
        let input = format!(
            "{}中{}界",
            "a".repeat(3 * 8192 - 1),
            "b".repeat(4 * 1024 * 1024 - 4)
        );
        let streamed = Arc::new(Mutex::new(String::new()));
        let sink = streamed.clone();
        let log: ToolLog = Arc::new(move |chunk| sink.lock().unwrap().push_str(chunk));
        let captured = drain_pipe(Some(input.as_bytes()), &log).unwrap();
        assert_eq!(*streamed.lock().unwrap(), input);
        assert_eq!(captured.len(), 4 * 1024 * 1024 - 1);
        assert!(input.ends_with(&captured));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn timeout_covers_inherited_pipes_after_the_group_leader_exits() {
        let start = Instant::now();
        let result = CommandRunner::new().run(
            Path::new("/bin/sh"),
            &["-c", "echo started; sleep 8 & exit 0"],
            None,
            None,
            Some(Duration::from_millis(200)),
            &CancelToken::new(),
            &noop_log(),
        );
        assert!(
            matches!(result, Err(OchetosError::Timeout { result: Some(res), .. }) if res.output == "started\n")
        );
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn timeout_kills_process_and_retains_partial_stderr() {
        let runner = CommandRunner::new();
        let cancel = CancelToken::new();
        let log = noop_log();
        #[cfg(target_os = "macos")]
        let err = runner
            .run(
                Path::new("/bin/sh"),
                &["-c", "echo partial-diag >&2; sleep 5"],
                None,
                None,
                Some(Duration::from_millis(200)),
                &cancel,
                &log,
            )
            .unwrap_err();

        #[cfg(target_os = "windows")]
        let err = runner
            .run(
                Path::new("cmd.exe"),
                &["/C", "echo partial-diag 1>&2 & ping -n 6 127.0.0.1 >nul"],
                None,
                None,
                Some(Duration::from_millis(250)),
                &cancel,
                &log,
            )
            .unwrap_err();

        match err {
            OchetosError::Timeout {
                result: Some(res), ..
            } => {
                assert!(res.error_output.contains("partial-diag"));
                assert!(!res.succeeded());
            }
            other => panic!("expected Timeout with partial result, got {other:?}"),
        }
    }

    #[test]
    fn cancellation_aborts_running_process_group() {
        let runner = CommandRunner::new();
        let cancel = CancelToken::new();
        let cancel_trigger = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            cancel_trigger.cancel();
        });
        let log = noop_log();

        #[cfg(target_os = "macos")]
        let res = runner.run(
            Path::new("/bin/sh"),
            &["-c", "trap '' TERM; sleep 10"],
            None,
            None,
            None,
            &cancel,
            &log,
        );

        #[cfg(target_os = "windows")]
        let res = runner.run(
            Path::new("cmd.exe"),
            &["/C", "ping -n 10 127.0.0.1 >nul"],
            None,
            None,
            None,
            &cancel,
            &log,
        );

        assert_eq!(res.unwrap_err(), OchetosError::Cancelled);
    }
}
