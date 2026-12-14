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

/// Cross-platform Ed25519-verified updater with foreground-task termination guard.
#[derive(Clone, Debug)]
pub struct AppUpdaterState {
    pub status: UpdateStatus,
    pub availability: Option<UpdateAvailability>,
    pub automatically_checks: bool,
    pub foreground_task_running: bool,
    pub needs_manual_restart: bool,
    pub staged_package: Option<PathBuf>,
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
            foreground_task_running: false,
            needs_manual_restart: false,
            staged_package: None,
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
    pub fn can_restart(&self) -> bool {
        self.status == UpdateStatus::WaitingToRestart
            && !self.foreground_task_running
            && self.staged_package.is_some()
    }

    pub fn set_foreground_task_running(&mut self, running: bool) {
        self.foreground_task_running = running;
        if running && self.staged_package.is_some() {
            self.needs_manual_restart = true;
            if self.status == UpdateStatus::Installing {
                self.status = UpdateStatus::WaitingToRestart;
            }
        }
    }

    #[must_use]
    pub const fn should_allow_termination(&self) -> bool {
        !(matches!(self.status, UpdateStatus::Installing) && self.needs_manual_restart)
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
    mut on_progress: impl FnMut(u64, Option<u64>),
) -> std::result::Result<PathBuf, UpdateFailure> {
    if !artifact.url.starts_with("https://") {
        return Err(UpdateFailure::Verification);
    }
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_mins(5))
        .build()
        .map_err(|_| UpdateFailure::Check)?;
    let mut resp = fetch_https(&client, &artifact.url, UpdateFailure::Check)?;
    let expected_len = resp
        .content_length()
        .or_else(|| (artifact.size > 0).then_some(artifact.size));

    let ext = match artifact.format.as_str() {
        "msix" => "msix",
        "dmg" => "dmg",
        _ => "pkg",
    };
    // Always stage in unvirtualized temp_dir so MSIX PackageManager can read the file URI.
    let dest = std::env::temp_dir().join(format!("Tekmor-update-{version}.{ext}"));
    let mut file = std::fs::File::create(&dest).map_err(|_| UpdateFailure::Location)?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut received = 0u64;
    on_progress(0, expected_len);

    loop {
        if cancel.is_cancelled() {
            let _ = std::fs::remove_file(&dest);
            return Err(UpdateFailure::Installation);
        }
        let n = resp.read(&mut buf).map_err(|_| UpdateFailure::Check)?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])
            .map_err(|_| UpdateFailure::Location)?;
        received += n as u64;
        on_progress(received, expected_len);
    }
    file.flush().map_err(|_| UpdateFailure::Location)?;

    let actual_sha = sha256_file(&dest, cancel).map_err(|_| UpdateFailure::Verification)?;
    if !actual_sha.eq_ignore_ascii_case(&artifact.sha256) {
        let _ = std::fs::remove_file(&dest);
        return Err(UpdateFailure::Verification);
    }
    Ok(dest)
}

/// Launches the staged update installer (MSIX deployment on Windows, DMG mount on macOS).
pub fn launch_staged_installer(package_path: &Path) -> std::result::Result<(), UpdateFailure> {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("/usr/bin/open")
            .arg(package_path)
            .spawn()
            .map_err(|_| UpdateFailure::Installation)?;
        Ok(())
    }

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        use windows::Foundation::Uri;
        use windows::Management::Deployment::{DeploymentOptions, PackageManager};
        use windows::core::HSTRING;

        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let canonical =
            dunce::canonicalize(package_path).unwrap_or_else(|_| package_path.to_path_buf());
        let uri_str = format!("file:///{}", canonical.to_string_lossy().replace('\\', "/"));
        let winrt_attempt = (|| -> windows::core::Result<()> {
            let manager = PackageManager::new()?;
            let uri = Uri::CreateUri(&HSTRING::from(&uri_str))?;
            let op =
                manager.AddPackageAsync(&uri, None, DeploymentOptions::ForceApplicationShutdown)?;
            let _ = op.get()?;
            Ok(())
        })();

        if winrt_attempt.is_ok() {
            return Ok(());
        }

        // Fallback via PowerShell Add-AppxPackage if WinRT deployment fails.
        let path_escaped = canonical.to_string_lossy().replace('\'', "''");
        let status = std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &format!("Add-AppxPackage -ForceApplicationShutdown -Path '{path_escaped}'"),
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .map_err(|_| UpdateFailure::Installation)?;
        if status.success() {
            Ok(())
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
                url: "https://example.com/Tekmor.msix".into(),
                sha256: "abc".into(),
                size: 1024,
                format: "msix".into(),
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

        assert!(matches!(
            evaluate_manifest(&parsed, "0.2.2"),
            UpdateAvailability::Downloadable { version, .. } if version == "0.3.0"
        ));
        assert_eq!(
            evaluate_manifest(&parsed, "0.3.0"),
            UpdateAvailability::UpToDate
        );
    }

    #[test]
    fn foreground_task_guard_blocks_silent_termination() {
        let mut updater = AppUpdaterState::new("0.2.2", None, None);
        updater.status = UpdateStatus::Installing;
        updater.staged_package = Some(PathBuf::from("pkg"));
        updater.set_foreground_task_running(true);
        assert_eq!(updater.status, UpdateStatus::WaitingToRestart);
        assert!(!updater.can_restart());
        updater.status = UpdateStatus::Installing;
        assert!(!updater.should_allow_termination());
    }
}
