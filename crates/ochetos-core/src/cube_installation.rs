use crate::command_runner::{CancelToken, CommandRunner, ToolLog};
use crate::cube_cli::CubeCLI;
use crate::error::{ErrorCode, OchetosError, Result, ok_if_found};
use crate::l10n;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;
use uuid::Uuid;

/// Bootstraps and verifies the pinned `cube` CLI wrapper binary.
pub struct CubeInstallation {
    pub directory: PathBuf,
    archive_url: String,
    expected_digest: String,
    runner: CommandRunner,
    installing: Mutex<bool>,
}

impl CubeInstallation {
    pub const VERSION: &'static str = "0.12.0";

    #[cfg(target_os = "macos")]
    pub const DOWNLOAD_URL: &'static str =
        "https://developer.st.com/bundles/c/cube-wrapper-0.12.0-aarch64-darwin.bundle";
    #[cfg(target_os = "macos")]
    pub const SHA256: &'static str =
        "66c9fbeda555e693b77fe27929ddc7340f5065c89adf73f82b768a0d07e7f19c";

    #[cfg(target_os = "windows")]
    pub const DOWNLOAD_URL: &'static str =
        "https://developer.st.com/bundles/c/cube-wrapper-0.12.0-x86_64-windows.bundle";
    #[cfg(target_os = "windows")]
    pub const SHA256: &'static str =
        "88c53158c550ef34cbe88ef9bb17828bb1c6e602745df427c7101058d0a97c0b";

    /// Default managed toolchain directory per OS.
    #[must_use]
    pub fn default_directory() -> PathBuf {
        directories::BaseDirs::new().map_or_else(
            || PathBuf::from("Toolchains"),
            |d| {
                let base = if cfg!(target_os = "macos") {
                    d.data_dir()
                } else {
                    d.data_local_dir()
                };
                base.join("Ochetos").join("Toolchains")
            },
        )
    }

    pub fn new(directory: impl Into<PathBuf>) -> Self {
        Self::with_source(
            directory,
            Self::DOWNLOAD_URL,
            Self::SHA256,
            CommandRunner::new(),
        )
    }

    pub fn with_source(
        directory: impl Into<PathBuf>,
        archive_url: impl Into<String>,
        expected_digest: impl Into<String>,
        runner: CommandRunner,
    ) -> Self {
        Self {
            directory: directory.into(),
            archive_url: archive_url.into(),
            expected_digest: expected_digest.into(),
            runner,
            installing: Mutex::new(false),
        }
    }

    fn version_dir(&self) -> PathBuf {
        self.directory.join("cube").join(Self::VERSION)
    }

    pub fn executable(&self) -> PathBuf {
        self.version_dir().join("bin").join(exe_name("cube"))
    }

    /// Loads the verified installation, or returns `None` if the managed version is missing.
    pub fn cli(&self) -> Result<Option<CubeCLI>> {
        let exe = self.executable();
        let stamp = self.version_dir().join(".ochetos.sha256");
        let Some(digest) = ok_if_found(std::fs::read_to_string(&stamp))? else {
            return Ok(None);
        };
        if digest != self.expected_digest || !is_executable_file(&exe) {
            return Ok(None);
        }
        Ok(Some(CubeCLI::new(exe, Some(self.directory.clone()))))
    }

    /// Returns the verified `CubeCLI`, installing it first if missing.
    pub fn ensure_cli(&self, cancel: &CancelToken, log: &ToolLog) -> Result<CubeCLI> {
        if let Some(cli) = self.cli()? {
            return Ok(cli);
        }
        self.install(cancel, log)?;
        self.cli()?.ok_or_else(invalid_install)
    }

    fn ensure_cli_unlocked(&self, cancel: &CancelToken, log: &ToolLog) -> Result<CubeCLI> {
        if let Some(cli) = self.cli()? {
            return Ok(cli);
        }
        self.install_unlocked(cancel, log)?;
        self.cli()?.ok_or_else(invalid_install)
    }

    /// Bootstraps `CubeCLI` if needed and installs all missing managed toolchain components.
    pub fn prepare_all_tools(&self, cancel: &CancelToken, log: &ToolLog) -> Result<()> {
        let _lock = ToolchainLock::acquire(&self.directory)?;
        let cli = self.ensure_cli_unlocked(cancel, log)?;
        cli.prepare_all_tools_unlocked(cancel, log)
    }

    /// Downloads (if remote), SHA-256 verifies, unpacks, probes `--version`, and swaps atomically.
    pub fn install(&self, cancel: &CancelToken, log: &ToolLog) -> Result<()> {
        let _lock = ToolchainLock::acquire(&self.directory)?;
        self.install_unlocked(cancel, log)
    }

    fn install_unlocked(&self, cancel: &CancelToken, log: &ToolLog) -> Result<()> {
        {
            let mut active = self
                .installing
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if *active {
                return Err(OchetosError::coded(
                    ErrorCode::ToolchainBusy,
                    "core.cube.installInProgress",
                ));
            }
            *active = true;
        }
        let _guard = std::mem::DropGuard::new(&self.installing, |flag| {
            *flag
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = false;
        });

        // On macOS, colon breaks PATH; on Windows drive-letter `C:` is valid, so disallow PATH separator `;` / extra colons.
        if !Self::is_valid_install_dir(&self.directory) {
            return Err(OchetosError::coded(
                ErrorCode::InvalidConfig,
                "core.cube.invalidDirectory",
            ));
        }

        let destination = self.version_dir();
        let container = self.directory.join("cube");
        std::fs::create_dir_all(&container)?;

        let staging = container.join(format!(".install-{}", Uuid::new_v4()));
        std::fs::create_dir(&staging)?;

        let mut cleanup = std::mem::DropGuard::new((staging.clone(), false), |(path, keep)| {
            if !keep {
                let _ = std::fs::remove_dir_all(path);
            }
        });

        let archive_path = if let Some(local) = local_file_path(&self.archive_url) {
            local
        } else {
            let msg = l10n::tr_args("core.cube.downloadBootstrapLog", &[Self::VERSION]);
            log(&format!("{msg}\n"));
            let dest = staging.join("download.bundle");
            download_https_file(&self.archive_url, &dest, cancel)?;
            dest
        };

        cancel.check()?;
        log(&format!(
            "{}\n",
            l10n::tr_args("core.cube.verifyingBootstrapLog", &[Self::VERSION])
        ));
        let actual_digest = sha256_file(&archive_path, cancel)?;
        if actual_digest != self.expected_digest {
            return Err(OchetosError::tr("core.cube.sha256Mismatch"));
        }

        let payload = staging.join("payload");
        std::fs::create_dir(&payload)?;
        log(&format!(
            "{}\n",
            l10n::tr_args("core.cube.unpackingBootstrapLog", &[Self::VERSION])
        ));
        unpack_bundle(&archive_path, &payload, cancel)?;

        let binary = payload.join("bin").join(exe_name("cube"));
        if !path_is_contained(&binary, &payload) || !is_executable_file(&binary) {
            return Err(invalid_install());
        }

        let probe_cli = CubeCLI::new(binary.clone(), Some(self.directory.clone()));
        let check = self.runner.run(
            &binary,
            &["--version"],
            None,
            Some(probe_cli.process_environment()),
            Some(Duration::from_secs(10)),
            cancel,
            log,
        )?;
        check.require_success(&l10n::tr("core.cube.opCheckInstallation"))?;
        if !check.output.contains(Self::VERSION) {
            return Err(OchetosError::tr("core.cube.unexpectedVersion"));
        }

        cancel.check()?;
        atomic_write_bytes(
            &payload.join(".ochetos.sha256"),
            self.expected_digest.as_bytes(),
        )?;

        if destination.exists() {
            let backup = staging.join("previous");
            std::fs::rename(&destination, &backup)?;
            cleanup.1 = true;
            if let Err(err) = std::fs::rename(&payload, &destination) {
                std::fs::rename(&backup, &destination).map_err(|restore| {
                    OchetosError::msg(l10n::tr_args(
                        "core.cube.restoreFailed",
                        &[
                            &err.to_string(),
                            &backup.display().to_string(),
                            &restore.to_string(),
                        ],
                    ))
                })?;
                cleanup.1 = false;
                return Err(OchetosError::Io(err.to_string()));
            }
            cleanup.1 = false;
        } else {
            std::fs::rename(&payload, &destination)?;
        }

        let done_msg = l10n::tr_args("core.cube.installedBootstrapLog", &[Self::VERSION]);
        log(&format!("{done_msg}\n"));
        Ok(())
    }

    fn is_valid_install_dir(path: &Path) -> bool {
        let s = path.to_string_lossy();
        if s.is_empty() || s.contains('\0') {
            return false;
        }
        #[cfg(target_os = "macos")]
        {
            !s.contains(':')
        }
        #[cfg(target_os = "windows")]
        {
            if s.contains(';') {
                return false;
            }
            // Allow only a single leading drive colon (e.g. `C:\...`), reject embedded colons.
            let rest = if s.as_bytes().get(1) == Some(&b':') {
                &s[2..]
            } else {
                &s[..]
            };
            !rest.contains(':')
        }
    }
}

pub(crate) fn exe_name(stem: &str) -> String {
    format!("{stem}{}", std::env::consts::EXE_SUFFIX)
}

/// Cross-process exclusive lock stored at `<toolchains>/.ochetos-install.lock`
/// (outside `bundles/` so `CubeCLI` never scans it).
pub(crate) struct ToolchainLock {
    file: File,
}

impl ToolchainLock {
    pub(crate) fn acquire(directory: &Path) -> Result<Self> {
        std::fs::create_dir_all(directory)?;
        let lock_path = directory.join(".ochetos-install.lock");
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)?;

        match file.try_lock() {
            Ok(()) => Ok(Self { file }),
            Err(std::fs::TryLockError::WouldBlock) => Err(OchetosError::coded(
                ErrorCode::ToolchainBusy,
                "core.cube.installInProgress",
            )),
            Err(std::fs::TryLockError::Error(err)) => Err(OchetosError::Io(err.to_string())),
        }
    }
}

impl Drop for ToolchainLock {
    fn drop(&mut self) {
        // Explicitly unlock before closing so a sibling thread's transient fork->exec
        // window on macOS cannot keep the `flock` open file description locked.
        let _ = self.file.unlock();
    }
}

pub(crate) fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::PermissionsExt;
        (meta.permissions().mode() & 0o111) != 0
    }
    #[cfg(target_os = "windows")]
    {
        path.extension().is_some_and(|e| {
            let lower = e.to_string_lossy().to_ascii_lowercase();
            matches!(lower.as_str(), "exe" | "cmd" | "bat" | "com")
        })
    }
}

pub(crate) fn is_strict_subpath(path: &Path, dir: &Path) -> bool {
    if cfg!(target_os = "windows") {
        let p = path.to_string_lossy().to_ascii_lowercase();
        let d = dir.to_string_lossy().to_ascii_lowercase();
        Path::new(&p).starts_with(Path::new(&d)) && p.len() > d.len()
    } else {
        path.starts_with(dir) && path != dir
    }
}

pub(crate) fn path_is_contained(path: &Path, directory: &Path) -> bool {
    let (Ok(resolved_dir), Ok(resolved_path)) =
        (dunce::canonicalize(directory), dunce::canonicalize(path))
    else {
        return false;
    };
    is_strict_subpath(&resolved_path, &resolved_dir)
}

pub fn sha256_file(path: &Path, cancel: &CancelToken) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        cancel.check()?;
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

pub(crate) fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| OchetosError::Io("missing parent directory".into()))?;
    std::fs::create_dir_all(parent)?;
    let tmp = parent.join(format!(".tmp-{}", Uuid::new_v4()));
    {
        let mut f = File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    if let Err(err) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(OchetosError::Io(err.to_string()));
    }
    Ok(())
}

fn local_file_path(url: &str) -> Option<PathBuf> {
    url.strip_prefix("file://").map_or_else(
        || (!url.contains("://")).then(|| PathBuf::from(url)),
        |rest| {
            #[cfg(target_os = "windows")]
            let clean = rest
                .strip_prefix('/')
                .filter(|s| s.as_bytes().get(1) == Some(&b':'))
                .unwrap_or(rest);
            #[cfg(target_os = "macos")]
            let clean = rest;
            Some(PathBuf::from(clean))
        },
    )
}

fn download_https_file(url: &str, destination: &Path, cancel: &CancelToken) -> Result<()> {
    if !url.starts_with("https://") {
        return Err(OchetosError::tr("core.cube.downloadFailed"));
    }
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_mins(5))
        .build()
        .map_err(|_| OchetosError::tr("core.cube.downloadFailed"))?;
    let mut resp = client
        .get(url)
        .send()
        .map_err(|_| OchetosError::tr("core.cube.downloadFailed"))?;
    if !resp.status().is_success() || resp.url().scheme() != "https" {
        return Err(OchetosError::tr("core.cube.downloadFailed"));
    }
    let mut out = File::create(destination)?;
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        cancel.check()?;
        let n = resp
            .read(&mut buf)
            .map_err(|_| OchetosError::tr("core.cube.downloadFailed"))?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
    }
    out.flush()?;
    Ok(())
}

fn invalid_install() -> OchetosError {
    OchetosError::tr("core.cube.invalidInstallation")
}

/// Pure-Rust cross-platform bundle unpacker (ZIP or tar.gz / tar) with path traversal protection.
fn unpack_bundle(archive_path: &Path, dest: &Path, cancel: &CancelToken) -> Result<()> {
    let mut header = [0u8; 4];
    {
        let mut f = File::open(archive_path)?;
        if f.read(&mut header)? < 2 {
            return Err(invalid_install());
        }
    }

    if &header[..2] == b"PK" {
        unpack_zip(archive_path, dest, cancel)
    } else if header[0] == 0x1F && header[1] == 0x8B {
        unpack_tar(
            flate2::read::GzDecoder::new(File::open(archive_path)?),
            dest,
            cancel,
        )
    } else {
        unpack_tar(File::open(archive_path)?, dest, cancel)
    }
}

fn validate_relative_archive_path(rel: &Path) -> Result<PathBuf> {
    let mut clean = PathBuf::new();
    for comp in rel.components() {
        match comp {
            Component::Normal(seg) => clean.push(seg),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(invalid_install());
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Err(invalid_install());
    }
    Ok(clean)
}

fn extract_entry_file(
    out_path: &Path,
    reader: &mut impl Read,
    unix_mode: Option<u32>,
) -> Result<()> {
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::io::copy(reader, &mut File::create(out_path)?)?;
    #[cfg(target_os = "macos")]
    if let Some(mode) = unix_mode {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(out_path, std::fs::Permissions::from_mode(mode));
    }
    #[cfg(not(target_os = "macos"))]
    let _ = unix_mode;
    Ok(())
}

fn unpack_zip(archive_path: &Path, dest: &Path, cancel: &CancelToken) -> Result<()> {
    let mut archive =
        zip::ZipArchive::new(File::open(archive_path)?).map_err(|_| invalid_install())?;
    for i in 0..archive.len() {
        cancel.check()?;
        let mut entry = archive.by_index(i).map_err(|_| invalid_install())?;
        let rel = entry.enclosed_name().ok_or_else(invalid_install)?;
        let out_path = dest.join(validate_relative_archive_path(&rel)?);
        if entry.is_dir() {
            std::fs::create_dir_all(&out_path)?;
        } else if entry.is_symlink() {
            return Err(invalid_install());
        } else {
            let mode = entry.unix_mode();
            extract_entry_file(&out_path, &mut entry, mode)?;
        }
    }
    Ok(())
}

fn unpack_tar<R: Read>(reader: R, dest: &Path, cancel: &CancelToken) -> Result<()> {
    let mut archive = tar::Archive::new(reader);
    for entry_res in archive.entries().map_err(|_| invalid_install())? {
        cancel.check()?;
        let mut entry = entry_res.map_err(|_| invalid_install())?;
        let rel = entry.path().map_err(|_| invalid_install())?.into_owned();
        if rel == Path::new(".") || rel == Path::new("./") {
            continue;
        }
        let out_path = dest.join(validate_relative_archive_path(&rel)?);
        let etype = entry.header().entry_type();
        if etype.is_dir() {
            std::fs::create_dir_all(&out_path)?;
        } else if etype.is_file() {
            let mode = entry.header().mode().ok();
            extract_entry_file(&out_path, &mut entry, mode)?;
        } else {
            // Reject symlinks/hardlinks or special devices in bootstrap archives.
            return Err(invalid_install());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_rejects_bad_digest_and_verifies_valid_zip_bundle() {
        let dir = std::env::temp_dir().join(format!("ochetos-inst-test-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let archive = dir.join("mock.bundle");

        // Build minimal ZIP containing bin/cube[.exe]
        {
            let file = File::create(&archive).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            let options = zip::write::SimpleFileOptions::default().unix_permissions(0o755);
            zip.start_file(format!("bin/{}", exe_name("cube")), options)
                .unwrap();
            #[cfg(target_os = "macos")]
            write!(
                zip,
                "#!/bin/sh\necho \"cube wrapper version: {}\"\n",
                CubeInstallation::VERSION
            )
            .unwrap();
            #[cfg(target_os = "windows")]
            zip.write_all(b"MZ").unwrap();
            zip.finish().unwrap();
        }

        let install_dir = dir.join("toolchains");
        let cancel = CancelToken::new();
        let log = crate::command_runner::noop_log();

        let bad = CubeInstallation::with_source(
            &install_dir,
            archive.to_string_lossy().into_owned(),
            "0".repeat(64),
            CommandRunner::new(),
        );
        assert!(bad.install(&cancel, &log).is_err());
        assert!(bad.cli().unwrap().is_none());

        #[cfg(target_os = "macos")]
        {
            let digest = sha256_file(&archive, &cancel).unwrap();
            let good = CubeInstallation::with_source(
                &install_dir,
                archive.to_string_lossy().into_owned(),
                digest,
                CommandRunner::new(),
            );
            let lines = std::sync::Arc::new(Mutex::new(String::new()));
            let lines_sink = lines.clone();
            let capture: ToolLog = std::sync::Arc::new(move |chunk| {
                lines_sink.lock().unwrap().push_str(chunk);
            });

            let cli = good.ensure_cli(&cancel, &capture).unwrap();
            assert_eq!(cli.executable, good.executable());
            let first_log = lines.lock().unwrap().clone();
            assert!(first_log.contains(CubeInstallation::VERSION));

            // Subsequent ensure_cli reuses the installed CLI without re-running installation.
            lines.lock().unwrap().clear();
            let reused = good.ensure_cli(&cancel, &capture).unwrap();
            assert_eq!(reused.executable, good.executable());
            assert!(lines.lock().unwrap().is_empty());
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn toolchain_lock_rejects_concurrent_acquisition_and_releases_on_drop() {
        let dir = std::env::temp_dir().join(format!("ochetos-lock-test-{}", Uuid::new_v4()));
        let first = ToolchainLock::acquire(&dir).unwrap();
        let err = ToolchainLock::acquire(&dir).err().unwrap();
        assert_eq!(err.code(), ErrorCode::ToolchainBusy);
        drop(first);
        let _reacquired = ToolchainLock::acquire(&dir).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
