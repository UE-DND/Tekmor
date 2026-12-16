use crate::command_runner::CancelToken;
use crate::cube_bundles::numeric_compare;
use crate::cube_installation::sha256_file;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::time::Duration;

/// Default Ed25519 public key (base64, 32 raw bytes) used to verify release manifests.
///
/// Empty or placeholder disables automatic signature verification unless injected via
/// `TEKMOR_UPDATE_PUBLIC_KEY`.
pub const DEFAULT_RELEASE_MANIFEST_URL: &str =
    "https://github.com/UE-DND/Tekmor/releases/latest/download/release-manifest.json";

/// Signed cross-platform release manifest (`version = 1`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseManifest {
    pub version: u32,
    pub app_version: String,
    pub release_url: String,
    pub notes_only: Option<bool>,
    pub artifacts: HashMap<String, ReleaseArtifact>,
}

/// One platform package entry inside [`ReleaseManifest`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseArtifact {
    pub url: String,
    pub sha256: String,
    pub size: u64,
    pub format: String,
    pub min_os: Option<String>,
}

/// Update session status mirroring `Tekmor-Swift`'s `AppUpdater.Status`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateStatus {
    Unavailable,
    Idle,
    Checking,
    Downloading {
        received: u64,
        expected: Option<u64>,
    },
    Verifying,
    WaitingToRestart,
    Installing,
    Failed(UpdateFailure),
}

/// Progress phase emitted by [`download_and_verify_artifact`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadProgress {
    Downloading {
        received: u64,
        expected: Option<u64>,
    },
    Verifying,
}

/// Outcome of applying a staged update package via [`launch_staged_installer`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallOutcome {
    /// Replacement is complete and the caller should exit immediately so the relauncher starts the new version.
    QuitToRelaunch,
    /// External installer exited without terminating this process.
    Completed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateFailure {
    Configuration,
    Check,
    Incompatible,
    Verification,
    Location,
    Installation,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateAvailability {
    UpToDate,
    Downloadable {
        version: String,
        artifact: ReleaseArtifact,
    },
    Announcement {
        version: String,
        url: Option<String>,
    },
}

/// Cross-platform Ed25519-verified updater state.
#[derive(Clone, Debug)]
pub struct AppUpdaterState {
    pub status: UpdateStatus,
    pub availability: Option<UpdateAvailability>,
    pub automatically_checks: bool,
    pub staged_package: Option<PathBuf>,
    pub download_cancel: Option<CancelToken>,
    pub installer_handoff: Arc<AtomicBool>,
    pub current_version: String,
    pub manifest_url: String,
    pub public_key_b64: Option<String>,
}

impl AppUpdaterState {
    pub fn new(
        current_version: impl Into<String>,
        manifest_url: Option<String>,
        public_key_b64: Option<String>,
    ) -> Self {
        let configured = public_key_b64
            .as_deref()
            .is_some_and(|k| decode_verifying_key(k).is_ok());
        Self {
            status: if configured {
                UpdateStatus::Idle
            } else {
                UpdateStatus::Unavailable
            },
            availability: None,
            automatically_checks: true,
            staged_package: None,
            download_cancel: None,
            installer_handoff: Arc::new(AtomicBool::new(false)),
            current_version: current_version.into(),
            manifest_url: manifest_url.unwrap_or_else(|| DEFAULT_RELEASE_MANIFEST_URL.into()),
            public_key_b64,
        }
    }

    #[must_use]
    pub const fn is_configured(&self) -> bool {
        !matches!(
            self.status,
            UpdateStatus::Unavailable | UpdateStatus::Failed(UpdateFailure::Configuration)
        )
    }

    #[must_use]
    pub const fn can_check(&self) -> bool {
        self.is_configured()
            && !matches!(
                self.status,
                UpdateStatus::Checking
                    | UpdateStatus::Downloading { .. }
                    | UpdateStatus::Verifying
                    | UpdateStatus::Installing
            )
    }

    #[must_use]
    pub const fn can_restart(&self) -> bool {
        matches!(self.status, UpdateStatus::WaitingToRestart) && self.staged_package.is_some()
    }

    /// Cancels an active update download if one is in progress.
    pub fn cancel_download(&self) {
        if let Some(cancel) = &self.download_cancel {
            cancel.cancel();
        }
    }

    /// Returns whether the platform installer has taken over and the app may exit cleanly.
    #[must_use]
    pub fn is_installer_handoff(&self) -> bool {
        self.installer_handoff.load(AtomicOrdering::Acquire)
    }
}

/// Registers the running process with Windows Restart Manager so silent updates can relaunch it.
#[cfg_attr(
    target_os = "macos",
    expect(
        clippy::missing_const_for_fn,
        reason = "Windows calls RegisterApplicationRestart at runtime"
    )
)]
pub fn register_application_restart() {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::System::Recovery::{
            RESTART_NO_CRASH, RESTART_NO_HANG, RESTART_NO_REBOOT, RegisterApplicationRestart,
        };
        use windows::core::PCWSTR;

        // SAFETY: Passing a null command line and valid restart flags requires no borrowed buffer.
        if let Err(err) = unsafe {
            RegisterApplicationRestart(
                PCWSTR::null(),
                RESTART_NO_CRASH | RESTART_NO_HANG | RESTART_NO_REBOOT,
            )
        } {
            eprintln!("RegisterApplicationRestart failed: {err}");
        }
    }
}

/// Returns the manifest artifact key for the current compile-time target.
#[must_use]
pub const fn current_platform_key() -> &'static str {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        "macos-arm64"
    }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        "windows-x64"
    }
    #[cfg(all(target_os = "windows", target_arch = "aarch64"))]
    {
        "windows-arm64"
    }
}

fn parse_os_version(version: &str) -> Option<[u32; 4]> {
    let trimmed = version.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut parts = [0u32; 4];
    for (count, seg) in trimmed.split('.').enumerate() {
        if count >= 4 || seg.is_empty() || !seg.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        parts[count] = seg.parse::<u32>().ok()?;
    }
    Some(parts)
}

/// Returns whether `current_version` satisfies `min_os`.
#[must_use]
pub fn is_os_compatible(current_version: &str, min_os: &str) -> bool {
    let Some(cur) = parse_os_version(current_version) else {
        return false;
    };
    let Some(min) = parse_os_version(min_os) else {
        return false;
    };
    cur >= min
}

fn current_os_version() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("/usr/bin/sw_vers")
            .arg("-productVersion")
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let ver = String::from_utf8(out.stdout).ok()?;
        let trimmed = ver.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    }

    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Foundation::ERROR_SUCCESS;
        use windows::Win32::System::Registry::{
            HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
        };
        use windows::core::w;

        let subkey = w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
        let read_dword = |name| -> Option<u32> {
            let mut value = 0u32;
            let mut size = u32::try_from(std::mem::size_of::<u32>()).ok()?;
            // SAFETY: `value` is a valid aligned `u32` matching `size`.
            let err = unsafe {
                RegGetValueW(
                    HKEY_LOCAL_MACHINE,
                    subkey,
                    name,
                    RRF_RT_REG_DWORD,
                    None,
                    Some((&raw mut value).cast()),
                    Some(&raw mut size),
                )
            };
            (err == ERROR_SUCCESS).then_some(value)
        };

        let major = read_dword(w!("CurrentMajorVersionNumber"))?;
        let minor = read_dword(w!("CurrentMinorVersionNumber")).unwrap_or(0);
        let mut buf = [0u16; 32];
        let mut size = u32::try_from(std::mem::size_of_val(&buf)).ok()?;
        // SAFETY: `buf` is a valid UTF-16 buffer whose byte capacity is passed in `size`.
        let err = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                subkey,
                w!("CurrentBuildNumber"),
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&raw mut size),
            )
        };
        if err != ERROR_SUCCESS {
            return None;
        }
        let len = (size as usize / 2).saturating_sub(1).min(buf.len());
        let build = String::from_utf16(&buf[..len]).ok()?;
        Some(format!("{major}.{minor}.{}.0", build.trim()))
    }
}

/// Verifies `manifest_bytes` against base64-encoded Ed25519 `signature_b64` and `public_key_b64`.
pub fn verify_manifest_signature(
    manifest_bytes: &[u8],
    signature_b64: &str,
    public_key_b64: &str,
) -> std::result::Result<ReleaseManifest, UpdateFailure> {
    let key = decode_verifying_key(public_key_b64)?;
    let sig_bytes = BASE64
        .decode(signature_b64.trim())
        .map_err(|_| UpdateFailure::Verification)?;
    let signature = Signature::from_slice(&sig_bytes).map_err(|_| UpdateFailure::Verification)?;
    key.verify(manifest_bytes, &signature)
        .map_err(|_| UpdateFailure::Verification)?;

    let manifest: ReleaseManifest =
        serde_json::from_slice(manifest_bytes).map_err(|_| UpdateFailure::Verification)?;
    if manifest.version != 1 || manifest.app_version.is_empty() {
        return Err(UpdateFailure::Verification);
    }
    Ok(manifest)
}

fn decode_verifying_key(public_key_b64: &str) -> std::result::Result<VerifyingKey, UpdateFailure> {
    let raw = BASE64
        .decode(public_key_b64.trim())
        .map_err(|_| UpdateFailure::Configuration)?;
    let arr: [u8; 32] = raw.try_into().map_err(|_| UpdateFailure::Configuration)?;
    VerifyingKey::from_bytes(&arr).map_err(|_| UpdateFailure::Configuration)
}

/// Evaluates whether a verified [`ReleaseManifest`] offers a newer update for this platform.
#[must_use]
pub fn evaluate_manifest(manifest: &ReleaseManifest, current_version: &str) -> UpdateAvailability {
    if numeric_compare(&manifest.app_version, current_version) != Ordering::Greater {
        return UpdateAvailability::UpToDate;
    }
    if manifest.notes_only != Some(true)
        && let Some(artifact) = manifest.artifacts.get(current_platform_key())
    {
        return UpdateAvailability::Downloadable {
            version: manifest.app_version.clone(),
            artifact: artifact.clone(),
        };
    }
    UpdateAvailability::Announcement {
        version: manifest.app_version.clone(),
        url: Some(manifest.release_url.clone()),
    }
}

fn fetch_https(
    client: &reqwest::blocking::Client,
    url: &str,
    err: UpdateFailure,
) -> std::result::Result<reqwest::blocking::Response, UpdateFailure> {
    let resp = client.get(url).send().map_err(|_| err)?;
    if !resp.status().is_success() || resp.url().scheme() != "https" {
        return Err(err);
    }
    Ok(resp)
}

/// Fetches and verifies the signed manifest (`<manifest_url>` + `<manifest_url>.sig`).
pub fn check_for_updates(
    manifest_url: &str,
    public_key_b64: &str,
    current_version: &str,
) -> std::result::Result<UpdateAvailability, UpdateFailure> {
    if !manifest_url.starts_with("https://") {
        return Err(UpdateFailure::Configuration);
    }
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|_| UpdateFailure::Check)?;

    let manifest_bytes = fetch_https(&client, manifest_url, UpdateFailure::Check)?
        .bytes()
        .map_err(|_| UpdateFailure::Check)?;
    let sig_b64 = fetch_https(
        &client,
        &format!("{manifest_url}.sig"),
        UpdateFailure::Verification,
    )?
    .text()
    .map_err(|_| UpdateFailure::Verification)?;

    let manifest = verify_manifest_signature(&manifest_bytes, &sig_b64, public_key_b64)?;
    Ok(evaluate_manifest(&manifest, current_version))
}

/// Downloads and SHA-256 verifies an update package into **unvirtualized** `std::env::temp_dir()`.
pub fn download_and_verify_artifact(
    artifact: &ReleaseArtifact,
    version: &str,
    cancel: &CancelToken,
    mut on_progress: impl FnMut(DownloadProgress),
) -> std::result::Result<PathBuf, UpdateFailure> {
    if !artifact.url.starts_with("https://") {
        return Err(UpdateFailure::Verification);
    }
    let ext = match artifact.format.as_str() {
        #[cfg(target_os = "windows")]
        "exe" => "exe",
        #[cfg(target_os = "macos")]
        "dmg" => "dmg",
        _ => return Err(UpdateFailure::Incompatible),
    };
    if let Some(min_os) = artifact.min_os.as_deref()
        && let Some(cur) = current_os_version()
        && !is_os_compatible(&cur, min_os)
    {
        return Err(UpdateFailure::Incompatible);
    }
    if cancel.is_cancelled() {
        return Err(UpdateFailure::Installation);
    }

    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_mins(5))
        .build()
        .map_err(|_| UpdateFailure::Check)?;
    let mut resp = fetch_https(&client, &artifact.url, UpdateFailure::Check)?;
    let expected_len = resp
        .content_length()
        .or_else(|| (artifact.size > 0).then_some(artifact.size));

    let dest = std::env::temp_dir().join(format!("Tekmor-update-{version}.{ext}"));
    let mut file = std::fs::File::create(&dest).map_err(|_| UpdateFailure::Location)?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut received = 0u64;
    on_progress(DownloadProgress::Downloading {
        received: 0,
        expected: expected_len,
    });

    loop {
        if cancel.is_cancelled() {
            let _ = std::fs::remove_file(&dest);
            return Err(UpdateFailure::Installation);
        }
        let n = resp.read(&mut buf).map_err(|_| {
            let _ = std::fs::remove_file(&dest);
            UpdateFailure::Check
        })?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).map_err(|_| {
            let _ = std::fs::remove_file(&dest);
            UpdateFailure::Location
        })?;
        received += n as u64;
        on_progress(DownloadProgress::Downloading {
            received,
            expected: expected_len,
        });
    }
    file.flush().map_err(|_| {
        let _ = std::fs::remove_file(&dest);
        UpdateFailure::Location
    })?;
    drop(file);

    on_progress(DownloadProgress::Verifying);
    let actual_sha = sha256_file(&dest, cancel).map_err(|_| {
        let _ = std::fs::remove_file(&dest);
        UpdateFailure::Verification
    })?;
    if !actual_sha.eq_ignore_ascii_case(&artifact.sha256) {
        let _ = std::fs::remove_file(&dest);
        return Err(UpdateFailure::Verification);
    }
    Ok(dest)
}

#[cfg(target_os = "macos")]
fn resolve_app_bundle_from_exe(exe: &Path) -> std::result::Result<PathBuf, UpdateFailure> {
    let macos_dir = exe.parent().ok_or(UpdateFailure::Location)?;
    let contents_dir = macos_dir.parent().ok_or(UpdateFailure::Location)?;
    let bundle_dir = contents_dir.parent().ok_or(UpdateFailure::Location)?;
    if macos_dir.file_name() != Some(std::ffi::OsStr::new("MacOS"))
        || contents_dir.file_name() != Some(std::ffi::OsStr::new("Contents"))
        || bundle_dir.extension() != Some(std::ffi::OsStr::new("app"))
        || !bundle_dir.join("Contents/Info.plist").is_file()
        || bundle_dir.to_string_lossy().contains("/AppTranslocation/")
    {
        return Err(UpdateFailure::Location);
    }
    Ok(bundle_dir.to_path_buf())
}

#[cfg(target_os = "macos")]
fn parse_hdiutil_mount_point(plist_xml: &str) -> std::result::Result<PathBuf, UpdateFailure> {
    let opt = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let doc = roxmltree::Document::parse_with_options(plist_xml, opt)
        .map_err(|_| UpdateFailure::Installation)?;
    for dict in doc
        .descendants()
        .filter(|node| node.is_element() && node.tag_name().name() == "dict")
    {
        let mut elements = dict.children().filter(roxmltree::Node::is_element);
        while let Some(key_node) = elements.next() {
            if key_node.tag_name().name() == "key" && key_node.text() == Some("mount-point") {
                if let Some(val_node) = elements.next()
                    && val_node.tag_name().name() == "string"
                    && let Some(path) = val_node.text()
                    && !path.trim().is_empty()
                {
                    return Ok(PathBuf::from(path));
                }
                break;
            }
        }
    }
    Err(UpdateFailure::Installation)
}

#[cfg(target_os = "macos")]
fn find_app_bundle_in_mount(mount_point: &Path) -> std::result::Result<PathBuf, UpdateFailure> {
    let preferred = mount_point.join("Tekmor.app");
    if preferred.is_dir() && preferred.join("Contents/Info.plist").is_file() {
        return Ok(preferred);
    }
    let mut apps = Vec::new();
    let entries = std::fs::read_dir(mount_point).map_err(|_| UpdateFailure::Verification)?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir()
            && path.extension() == Some(std::ffi::OsStr::new("app"))
            && path.join("Contents/Info.plist").is_file()
        {
            apps.push(path);
        }
    }
    if apps.len() == 1 {
        return Ok(apps.remove(0));
    }
    Err(UpdateFailure::Verification)
}

#[cfg(target_os = "macos")]
fn verify_staged_app(staged_app: &Path, current_bundle: &Path) -> Result<(), UpdateFailure> {
    use crate::command_runner::{CommandRunner, noop_log};
    let identity = |bundle: &Path| {
        let path = bundle.to_str().ok_or(UpdateFailure::Verification)?;
        let result = CommandRunner::new()
            .run(
                Path::new("/usr/bin/codesign"),
                &["-dvvv", path],
                None,
                None,
                Some(Duration::from_secs(30)),
                &CancelToken::new(),
                &noop_log(),
            )
            .map_err(|_| UpdateFailure::Verification)?;
        if !result.succeeded() {
            return Err(UpdateFailure::Verification);
        }
        let field = |prefix: &str| {
            result
                .error_output
                .lines()
                .find_map(|line| line.strip_prefix(prefix))
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .ok_or(UpdateFailure::Verification)
        };
        let team = match field("TeamIdentifier=")? {
            "not set" if field("Signature=")? == "adhoc" => None,
            "not set" => return Err(UpdateFailure::Verification),
            team => Some(team.to_owned()),
        };
        Ok((field("Identifier=")?.to_owned(), team))
    };
    let verify = CommandRunner::new()
        .run(
            Path::new("/usr/bin/codesign"),
            &[
                "--verify",
                "--deep",
                "--strict",
                staged_app.to_str().ok_or(UpdateFailure::Verification)?,
            ],
            None,
            None,
            Some(Duration::from_secs(60)),
            &CancelToken::new(),
            &noop_log(),
        )
        .map_err(|_| UpdateFailure::Verification)?;
    if !verify.succeeded() {
        return Err(UpdateFailure::Verification);
    }
    let (current_id, current_team) = identity(current_bundle)?;
    let (new_id, new_team) = identity(staged_app)?;
    if current_id != new_id || (current_team.is_some() && current_team != new_team) {
        return Err(UpdateFailure::Verification);
    }
    Ok(())
}

#[cfg(target_os = "macos")]
struct DmgMountGuard {
    mount_point: PathBuf,
}

#[cfg(target_os = "macos")]
impl Drop for DmgMountGuard {
    fn drop(&mut self) {
        let detached = std::process::Command::new("/usr/bin/hdiutil")
            .arg("detach")
            .arg(&self.mount_point)
            .arg("-quiet")
            .status()
            .is_ok_and(|s| s.success());
        if !detached {
            let _ = std::process::Command::new("/usr/bin/hdiutil")
                .arg("detach")
                .arg(&self.mount_point)
                .args(["-force", "-quiet"])
                .status();
        }
    }
}

#[cfg(target_os = "macos")]
struct StageDirGuard {
    dir: PathBuf,
    armed: bool,
}

#[cfg(target_os = "macos")]
impl StageDirGuard {
    const fn new(dir: PathBuf) -> Self {
        Self { dir, armed: true }
    }

    const fn disarm(&mut self) {
        self.armed = false;
    }
}

#[cfg(target_os = "macos")]
impl Drop for StageDirGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

#[cfg(target_os = "macos")]
fn stage_and_swap_macos_dmg(
    package_path: &Path,
    current_bundle: &Path,
    stage_dir: &Path,
) -> std::result::Result<(), UpdateFailure> {
    let mount_dir = stage_dir.join("mnt");
    std::fs::create_dir(&mount_dir).map_err(|_| UpdateFailure::Location)?;
    let attach = std::process::Command::new("/usr/bin/hdiutil")
        .args(["attach", "-nobrowse", "-readonly", "-plist", "-mountpoint"])
        .arg(&mount_dir)
        .arg(package_path)
        .output()
        .map_err(|_| UpdateFailure::Installation)?;
    if !attach.status.success() {
        return Err(UpdateFailure::Installation);
    }
    let plist_xml = String::from_utf8(attach.stdout).map_err(|_| UpdateFailure::Installation)?;
    let mount_point = parse_hdiutil_mount_point(&plist_xml)?;
    let mount_guard = DmgMountGuard {
        mount_point: mount_point.clone(),
    };

    let source_app = find_app_bundle_in_mount(&mount_point)?;
    let staged_app = stage_dir.join("Tekmor.app");
    let ditto_status = std::process::Command::new("/usr/bin/ditto")
        .arg(&source_app)
        .arg(&staged_app)
        .status()
        .map_err(|_| UpdateFailure::Installation)?;
    if !ditto_status.success() {
        return Err(UpdateFailure::Installation);
    }
    drop(mount_guard);

    let xattr_status = std::process::Command::new("/usr/bin/xattr")
        .args(["-dr", "com.apple.quarantine"])
        .arg(&staged_app)
        .status()
        .map_err(|_| UpdateFailure::Installation)?;
    if !xattr_status.success() {
        return Err(UpdateFailure::Installation);
    }

    verify_staged_app(&staged_app, current_bundle)?;

    swap_bundles(current_bundle, &staged_app)
}

#[cfg(target_os = "macos")]
fn swap_bundles(current: &Path, staged: &Path) -> Result<(), UpdateFailure> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let path =
        |p: &Path| CString::new(p.as_os_str().as_bytes()).map_err(|_| UpdateFailure::Location);
    let current = path(current)?;
    let staged = path(staged)?;
    // SAFETY: Both C strings are NUL-terminated and live for the entire syscall.
    if unsafe { libc::renamex_np(current.as_ptr(), staged.as_ptr(), libc::RENAME_SWAP) } != 0 {
        return Err(UpdateFailure::Location);
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn install_macos_dmg(
    package_path: &Path,
    handoff: &AtomicBool,
) -> std::result::Result<(), UpdateFailure> {
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;

    let exe = std::env::current_exe().map_err(|_| UpdateFailure::Location)?;
    let current_bundle = resolve_app_bundle_from_exe(&exe)?;
    let install_parent = current_bundle.parent().ok_or(UpdateFailure::Location)?;

    let pid = std::process::id();
    let stage_dir = install_parent.join(format!(".Tekmor-update-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&stage_dir).map_err(|_| UpdateFailure::Location)?;
    let mut stage_guard = StageDirGuard::new(stage_dir.clone());

    stage_and_swap_macos_dmg(package_path, &current_bundle, &stage_dir)?;

    let script = concat!(
        "pid=\"$1\"; app=\"$2\"; stage=\"$3\"; pkg=\"$4\"; ",
        "while kill -0 \"$pid\" 2>/dev/null; do sleep 0.1; done; ",
        "/usr/bin/open -n \"$app\" && ",
        "rm -rf \"$stage\" \"$pkg\""
    );
    let mut cmd = std::process::Command::new("/bin/sh");
    cmd.args(["-c", script, "tekmor-relaunch"])
        .arg(pid.to_string())
        .arg(&current_bundle)
        .arg(&stage_dir)
        .arg(package_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: `setpgid(0, 0)` is async-signal-safe and detaches the relaunch helper into its own process group.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setpgid(0, 0) == 0 {
                Ok(())
            } else {
                Err(std::io::Error::last_os_error())
            }
        });
    }
    if cmd.spawn().is_err() {
        if let Err(err) = swap_bundles(&current_bundle, &stage_dir.join("Tekmor.app")) {
            stage_guard.disarm();
            eprintln!(
                "Could not roll back update. Backup retained in {}",
                stage_dir.display()
            );
            return Err(err);
        }
        return Err(UpdateFailure::Installation);
    }

    stage_guard.disarm();
    handoff.store(true, AtomicOrdering::Release);
    Ok(())
}

/// Applies the staged update package and initiates application restart.
///
/// On macOS, mounts the DMG, verifies the bundle signature, atomically replaces the running
/// `.app` bundle, and spawns a detached relaunch helper waiting for this PID to exit.
/// On Windows, launches the Inno Setup installer silently with `/CLOSEAPPLICATIONS` and
/// `/RESTARTAPPLICATIONS` and sets `handoff` once elevated execution begins.
pub fn launch_staged_installer(
    package_path: &Path,
    handoff: &AtomicBool,
) -> std::result::Result<InstallOutcome, UpdateFailure> {
    handoff.store(false, AtomicOrdering::Release);

    #[cfg(target_os = "macos")]
    {
        install_macos_dmg(package_path, handoff)?;
        Ok(InstallOutcome::QuitToRelaunch)
    }

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
        use windows::Win32::System::Threading::{
            GetExitCodeProcess, INFINITE, WaitForSingleObject,
        };
        use windows::Win32::UI::Shell::{
            SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
        };
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        use windows::core::PCWSTR;

        let installer_path: Vec<u16> = package_path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let parameters = windows::core::w!(
            "/VERYSILENT /SUPPRESSMSGBOXES /SP- /NORESTART /CLOSEAPPLICATIONS /RESTARTAPPLICATIONS"
        );
        let operation = windows::core::w!("runas");
        let cb_size = u32::try_from(size_of::<SHELLEXECUTEINFOW>())
            .map_err(|_| UpdateFailure::Installation)?;
        let mut sei = SHELLEXECUTEINFOW {
            cbSize: cb_size,
            fMask: SEE_MASK_NOCLOSEPROCESS,
            lpVerb: operation,
            lpFile: PCWSTR(installer_path.as_ptr()),
            lpParameters: parameters,
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };

        // SAFETY: All `PCWSTR` fields point to valid null-terminated UTF-16 buffers outliving the call.
        unsafe { ShellExecuteExW(&raw mut sei) }.map_err(|_| UpdateFailure::Installation)?;

        if sei.hProcess.is_invalid() {
            return Err(UpdateFailure::Installation);
        }

        handoff.store(true, AtomicOrdering::Release);
        // SAFETY: `sei.hProcess` is a valid non-null process handle returned by `ShellExecuteExW`.
        let wait_result = unsafe { WaitForSingleObject(sei.hProcess, INFINITE) };
        let mut exit_code = 1u32;
        // SAFETY: `sei.hProcess` remains open until `CloseHandle` below.
        let got_exit = unsafe { GetExitCodeProcess(sei.hProcess, &raw mut exit_code) }.is_ok();
        // SAFETY: `sei.hProcess` was opened via `SEE_MASK_NOCLOSEPROCESS` and is closed once.
        let _ = unsafe { CloseHandle(sei.hProcess) };

        handoff.store(false, AtomicOrdering::Release);
        if wait_result == WAIT_OBJECT_0 && got_exit && exit_code == 0 {
            Ok(InstallOutcome::Completed)
        } else {
            Err(UpdateFailure::Installation)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    #[test]
    fn verifies_signed_manifest_rejects_tampering_and_evaluates_versions() {
        let signing = SigningKey::from_bytes(&[7u8; 32]);
        let verifying_b64 =
            base64::engine::general_purpose::STANDARD.encode(signing.verifying_key().as_bytes());

        let mut artifacts = HashMap::new();
        artifacts.insert(
            current_platform_key().to_string(),
            ReleaseArtifact {
                url: "https://example.com/Tekmor-setup.exe".into(),
                sha256: "abc".into(),
                size: 1024,
                format: "exe".into(),
                min_os: None,
            },
        );
        let manifest = ReleaseManifest {
            version: 1,
            app_version: "0.3.0".into(),
            release_url: "https://example.com/release".into(),
            notes_only: Some(false),
            artifacts,
        };
        let bytes = serde_json::to_vec(&manifest).unwrap();
        let sig_b64 =
            base64::engine::general_purpose::STANDARD.encode(signing.sign(&bytes).to_bytes());

        let parsed = verify_manifest_signature(&bytes, &sig_b64, &verifying_b64).unwrap();
        assert_eq!(parsed, manifest);

        let mut tampered = bytes;
        tampered[0] = b' ';
        assert_eq!(
            verify_manifest_signature(&tampered, &sig_b64, &verifying_b64),
            Err(UpdateFailure::Verification)
        );

        std::assert_matches!(
            evaluate_manifest(&parsed, "0.2.2"),
            UpdateAvailability::Downloadable { version, .. } if version == "0.3.0"
        );
        assert_eq!(
            evaluate_manifest(&parsed, "0.3.0"),
            UpdateAvailability::UpToDate
        );
    }

    #[test]
    fn os_version_compatibility_handles_short_and_four_part_versions() {
        assert!(is_os_compatible("15.2", "15.0"));
        assert!(is_os_compatible("15", "15.0"));
        assert!(!is_os_compatible("15.0", "15.1"));
        assert!(is_os_compatible("10.0.22631.0", "10.0.18362.0"));
        assert!(!is_os_compatible("10.0.17763.0", "10.0.18362.0"));
        assert!(!is_os_compatible("invalid", "15.0"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn parses_hdiutil_mount_point_and_validates_bundle_paths() {
        let plist = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>system-entities</key>
    <array>
        <dict>
            <key>dev-entry</key>
            <string>/dev/disk6</string>
        </dict>
        <dict>
            <key>dev-entry</key>
            <string>/dev/disk7s1</string>
            <key>mount-point</key>
            <string>/Volumes/Tekmor 1</string>
        </dict>
    </array>
</dict>
</plist>"#;
        assert_eq!(
            parse_hdiutil_mount_point(plist),
            Ok(PathBuf::from("/Volumes/Tekmor 1"))
        );

        let root = std::env::temp_dir().join(format!("tekmor-bundle-{}", uuid::Uuid::new_v4()));
        let bundle = root.join("Tekmor.app");
        let exe = bundle.join("Contents/MacOS/Tekmor");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(bundle.join("Contents/Info.plist"), "<plist/>").unwrap();
        std::fs::write(&exe, b"").unwrap();
        let _cleanup = std::mem::DropGuard::new(root, |d| {
            let _ = std::fs::remove_dir_all(d);
        });

        assert_eq!(resolve_app_bundle_from_exe(&exe), Ok(bundle));

        let translocated = PathBuf::from(
            "/private/var/folders/xx/AppTranslocation/UUID/d/Tekmor.app/Contents/MacOS/Tekmor",
        );
        assert_eq!(
            resolve_app_bundle_from_exe(&translocated),
            Err(UpdateFailure::Location)
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn stages_and_swaps_signed_app_bundle_from_dmg() {
        let root = std::env::temp_dir().join(format!("tekmor-dmg-swap-{}", uuid::Uuid::new_v4()));
        let _cleanup = std::mem::DropGuard::new(root.clone(), |d| {
            let _ = std::fs::remove_dir_all(d);
        });

        let make_app = |parent: &Path, version: &str| -> PathBuf {
            let app = parent.join("Tekmor.app");
            let macos_dir = app.join("Contents/MacOS");
            std::fs::create_dir_all(&macos_dir).unwrap();
            let plist = format!(
                concat!(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
                    "<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" ",
                    "\"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n",
                    "<plist version=\"1.0\"><dict>\n",
                    "<key>CFBundleExecutable</key><string>Tekmor</string>\n",
                    "<key>CFBundleIdentifier</key><string>com.tekmor.Tekmor</string>\n",
                    "<key>CFBundlePackageType</key><string>APPL</string>\n",
                    "<key>CFBundleShortVersionString</key><string>{version}</string>\n",
                    "<key>CFBundleVersion</key><string>{version}</string>\n",
                    "</dict></plist>\n"
                ),
                version = version
            );
            std::fs::write(app.join("Contents/Info.plist"), plist).unwrap();
            // Copy a real signed Mach-O binary so `codesign --verify --deep --strict` succeeds.
            std::fs::copy("/usr/bin/true", macos_dir.join("Tekmor")).unwrap();
            let sign = std::process::Command::new("/usr/bin/codesign")
                .args(["--force", "--sign", "-"])
                .arg(&app)
                .status()
                .unwrap();
            assert!(sign.success());
            app
        };

        let install_dir = root.join("Applications");
        let dmg_src = root.join("dmg-src");
        let stage_dir = root.join("stage");
        std::fs::create_dir_all(&install_dir).unwrap();
        std::fs::create_dir_all(&dmg_src).unwrap();
        std::fs::create_dir_all(&stage_dir).unwrap();

        let current_app = make_app(&install_dir, "0.4.0");
        let _new_app = make_app(&dmg_src, "0.5.0");
        let dmg_path = root.join("Tekmor-0.5.0-macos-arm64.dmg");
        let vol_name = format!("TekmorTest-{}", uuid::Uuid::new_v4());
        let create = std::process::Command::new("/usr/bin/hdiutil")
            .args(["create", "-volname", &vol_name, "-srcfolder"])
            .arg(&dmg_src)
            .args(["-ov", "-format", "UDZO"])
            .arg(&dmg_path)
            .status()
            .unwrap();
        assert!(create.success());

        stage_and_swap_macos_dmg(&dmg_path, &current_app, &stage_dir).unwrap();

        let updated_plist =
            std::fs::read_to_string(current_app.join("Contents/Info.plist")).unwrap();
        assert!(updated_plist.contains("<string>0.5.0</string>"));
        let verify = std::process::Command::new("/usr/bin/codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(&current_app)
            .status()
            .unwrap();
        assert!(verify.success());
    }
}
