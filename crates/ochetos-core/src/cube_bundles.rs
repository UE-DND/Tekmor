use crate::command_runner::{CancelToken, CommandRunner, ToolLog};
use crate::cube_cli::{CubeCLI, ResolvedCommand};
use crate::cube_installation::{ToolchainLock, exe_name, is_executable_file, path_is_contained};
use crate::error::{ErrorCode, OchetosError, Result, ok_if_found};
use crate::l10n;
use serde::Deserialize;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;
use uuid::Uuid;

pub const DEFAULT_BUILD_NAMES: [&str; 3] = ["cmake", "gnu-tools-for-stm32", "ninja"];
pub const PROGRAMMER_BUNDLE_NAME: &str = "programmer";
const MANAGED_BUNDLE_NAMES: [&str; 4] = ["cmake", "gnu-tools-for-stm32", "ninja", "programmer"];

/// One installed or missing managed `CubeCLI` component bundle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CubeBundle {
    pub name: String,
    pub version: String,
    pub platform: String,
    pub path: Option<PathBuf>,
    pub installed: bool,
}

impl CubeBundle {
    #[must_use]
    pub fn id(&self) -> String {
        format!("{}@{}:{}", self.name, self.version, self.platform)
    }

    fn placeholder(name: &str) -> Self {
        Self {
            name: name.to_string(),
            version: String::new(),
            platform: CubeCLI::host_platform().to_string(),
            path: None,
            installed: false,
        }
    }
}

/// Online registry entry returned by `cube --json bundle list-online`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CubeOnlineBundle {
    pub name: String,
    pub version: String,
    pub platform: String,
    pub packed_size: Option<i64>,
}

/// Managed tools status, verified fallback versions, and obsolete versions eligible for cleanup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CubeToolStatus {
    pub build_bundles: Vec<CubeBundle>,
    pub programmer_bundles: Vec<CubeBundle>,
    pub previous_bundles: Vec<CubeBundle>,
    pub obsolete_bundles: Vec<CubeBundle>,
    pub installed_versions: Vec<CubeBundle>,
    pub build_issue: Option<String>,
    pub programmer_issue: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct CubeBuildRuntime {
    pub cli: CubeCLI,
    pub gcc: Option<PathBuf>,
    pub bundles: Vec<CubeBundle>,
}

impl CubeCLI {
    #[must_use]
    pub fn default_build_bundles() -> Vec<CubeBundle> {
        DEFAULT_BUILD_NAMES
            .iter()
            .map(|name| CubeBundle::placeholder(name))
            .collect()
    }

    #[must_use]
    pub fn default_programmer_bundles() -> Vec<CubeBundle> {
        vec![CubeBundle::placeholder(PROGRAMMER_BUNDLE_NAME)]
    }

    /// Reports the active tools, verified fallback versions, and versions eligible for cleanup.
    pub fn tool_status(&self, cancel: &CancelToken) -> Result<CubeToolStatus> {
        self.tool_status_inner(true, cancel)
    }

    pub(crate) fn tool_status_inner(
        &self,
        include_version_history: bool,
        cancel: &CancelToken,
    ) -> Result<CubeToolStatus> {
        let installed = self.installed_bundles(cancel)?;
        let mut active: HashMap<String, CubeBundle> = HashMap::new();
        let mut issues: HashMap<String, String> = HashMap::new();
        let mut previous = Vec::new();
        let mut obsolete = Vec::new();
        let mut installed_versions = Vec::new();

        for name in MANAGED_BUNDLE_NAMES {
            let versions = Self::sorted_bundles(name, &installed);
            let Some(bundle) = versions.first().cloned() else {
                continue;
            };
            installed_versions.extend(versions.iter().cloned());
            active.insert(name.to_string(), bundle.clone());
            let older: Vec<CubeBundle> = versions
                .into_iter()
                .filter(|b| Self::is_newer_version(&bundle.version, &b.version))
                .collect();
            let check_history = include_version_history && !older.is_empty();
            let issue = self.bundle_issue(&bundle, !older.is_empty(), check_history, cancel)?;
            if let Some(ref msg) = issue {
                issues.insert(name.to_string(), msg.clone());
            }

            if check_history {
                let mut fallback: Option<CubeBundle> = None;
                for (idx, candidate) in older.iter().enumerate() {
                    if self
                        .candidate_registry(candidate)?
                        .bundle_issue(candidate, true, true, cancel)?
                        .is_none()
                    {
                        fallback = Some(candidate.clone());
                        if idx == 0 {
                            previous.push(candidate.clone());
                        }
                        break;
                    }
                }
                if issue.is_none() || fallback.is_some() {
                    for old in older {
                        if fallback.as_ref().is_none_or(|fb| fb.version != old.version) {
                            obsolete.push(old);
                        }
                    }
                }
            }
        }

        let build: Vec<CubeBundle> = Self::default_build_bundles()
            .into_iter()
            .map(|def| active.get(&def.name).cloned().unwrap_or(def))
            .collect();
        let missing: Vec<&str> = build
            .iter()
            .filter(|b| !b.installed)
            .map(|b| b.name.as_str())
            .collect();
        let has_programmer = active.contains_key(PROGRAMMER_BUNDLE_NAME);

        let build_issue = if missing.is_empty() {
            build.iter().find_map(|b| issues.get(&b.name).cloned())
        } else {
            Some(Self::missing_build_bundles_message(&missing))
        };
        let programmer_issue = if has_programmer {
            issues.get(PROGRAMMER_BUNDLE_NAME).cloned()
        } else {
            Some(Self::missing_bundle_message(PROGRAMMER_BUNDLE_NAME))
        };

        Ok(CubeToolStatus {
            build_bundles: build,
            programmer_bundles: active
                .get(PROGRAMMER_BUNDLE_NAME)
                .cloned()
                .map_or_else(Self::default_programmer_bundles, |b| vec![b]),
            previous_bundles: previous,
            obsolete_bundles: obsolete,
            installed_versions,
            build_issue,
            programmer_issue,
        })
    }

    /// Numeric-aware version comparison (`"10.0"` > `"2.0"`).
    #[must_use]
    pub fn is_newer_version(lhs: &str, rhs: &str) -> bool {
        numeric_compare(lhs, rhs) == Ordering::Greater
    }

    #[must_use]
    pub fn major_version(version: &str) -> Option<u64> {
        let end = version.bytes().take_while(u8::is_ascii_digit).count();
        (end > 0).then(|| version[..end].parse().ok()).flatten()
    }

    pub fn latest_online_bundles(
        &self,
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<HashMap<String, CubeOnlineBundle>> {
        let result = self.run(
            &["--json", "bundle", "list-online"],
            None,
            Some(Duration::from_secs(30)),
            cancel,
            log,
        )?;
        result.require_success(&l10n::tr("core.cube.opListOnlineBundles"))?;
        let entries: Vec<OnlineBundleJson> =
            serde_json::from_str(&result.output).map_err(|e| OchetosError::Io(e.to_string()))?;
        let supported: HashSet<&str> = MANAGED_BUNDLE_NAMES.into_iter().collect();
        let mut latest: HashMap<String, CubeOnlineBundle> = HashMap::new();

        for entry in entries {
            let name = entry.details.name;
            let version = entry.details.version;
            let platform = entry.details.platform;
            if name.is_empty() || version.is_empty() {
                return Err(OchetosError::tr("core.cube.invalidOnlineBundleInfo"));
            }
            if !supported.contains(name.as_str()) || !Self::supports_platform(&platform) {
                continue;
            }
            let candidate = CubeOnlineBundle {
                name: name.clone(),
                version,
                platform,
                packed_size: entry.packed_size,
            };
            let replace = latest.get(&name).is_none_or(|existing| {
                Self::compare_bundle(
                    &candidate.version,
                    &candidate.platform,
                    &existing.version,
                    &existing.platform,
                )
                .is_gt()
            });
            if replace {
                latest.insert(name, candidate);
            }
        }
        Ok(latest)
    }

    pub fn prepare_all_tools(&self, cancel: &CancelToken, log: &ToolLog) -> Result<()> {
        let _lock = self.acquire_toolchain_lock()?;
        self.prepare_all_tools_unlocked(cancel, log)
    }

    pub(crate) fn prepare_all_tools_unlocked(
        &self,
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<()> {
        self.install_missing_bundles(
            &MANAGED_BUNDLE_NAMES,
            &l10n::tr("core.cube.opPrepareAll"),
            cancel,
            log,
        )?;
        let status = self.tool_status_inner(false, cancel)?;
        if let Some(issue) = status.build_issue.or(status.programmer_issue) {
            return Err(OchetosError::msg(issue));
        }
        let _ = self.build_runtime_using(&status.build_bundles)?;
        Ok(())
    }

    fn acquire_toolchain_lock(&self) -> Result<Option<ToolchainLock>> {
        self.directory
            .as_deref()
            .map(ToolchainLock::acquire)
            .transpose()
    }

    fn install_missing_bundles(
        &self,
        required: &[&str],
        operation: &str,
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<()> {
        let installed_names: HashSet<String> = self
            .installed_bundles(cancel)?
            .into_iter()
            .map(|b| b.name)
            .collect();
        let missing: Vec<&str> = required
            .iter()
            .copied()
            .filter(|name| !installed_names.contains(*name))
            .collect();
        let targets = if missing.is_empty() {
            required
        } else {
            missing.as_slice()
        };
        let joined = targets.join(", ");
        log(&format!(
            "{}\n",
            l10n::tr_args("core.cube.installingBundlesLog", &[&joined])
        ));
        let mut args = vec!["bundle", "install", "--yes"];
        args.extend_from_slice(targets);
        let result = self.run(&args, None, None, cancel, log)?;
        result.require_success(operation)
    }

    /// Stages and verifies an exact newer version before publishing atomically into the registry.
    pub fn update_bundle(
        &self,
        name: &str,
        target_version: &str,
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<()> {
        let _lock = self.acquire_toolchain_lock()?;
        Self::require_supported_bundle(name)?;
        let Some(registry_str) = self.process_environment.get("CUBE_BUNDLE_PATH") else {
            return Err(OchetosError::tr("core.cube.invalidBundleInfo"));
        };
        let registry_path = Path::new(registry_str);
        if !registry_path.is_absolute() || !Self::is_bundle_path_component(target_version) {
            return Err(OchetosError::tr("core.cube.invalidBundleInfo"));
        }
        let Some(current) = self.newest_installed_bundle(name, cancel)? else {
            return Err(OchetosError::tr("core.cube.bundleVersionChanged"));
        };
        if !Self::is_newer_version(target_version, &current.version) {
            return Err(OchetosError::tr("core.cube.bundleVersionChanged"));
        }

        let registry =
            dunce::canonicalize(registry_path).unwrap_or_else(|_| registry_path.to_path_buf());
        let parent = registry
            .parent()
            .ok_or_else(|| OchetosError::tr("core.cube.invalidBundleInfo"))?;
        // CubeCLI skips dot-prefixed registry roots when recursively listing installed versions.
        let stage = parent.join(format!("bundle-update-{}", Uuid::new_v4()));
        std::fs::create_dir(&stage)?;
        let _guard = std::mem::DropGuard::new((stage.clone(), log.clone()), |(path, log)| {
            if path.exists()
                && let Err(e) = std::fs::remove_dir_all(&path)
            {
                log(&format!("{e}\n"));
            }
        });

        let staged = self.isolated_registry(&stage);
        let spec = format!("{name}@{target_version}");
        let result = staged.run(
            &["bundle", "install", "--yes", &spec],
            None,
            Some(Duration::from_mins(30)),
            cancel,
            log,
        )?;
        result.require_success(&l10n::tr_args("core.cube.opUpdateBundle", &[name]))?;

        let downloaded = staged.installed_bundles(cancel)?;
        let candidate = downloaded
            .iter()
            .find(|b| b.name == name && b.version == target_version)
            .cloned()
            .ok_or_else(|| OchetosError::tr("core.cube.bundleVersionChanged"))?;
        let candidate_rel = Self::staged_bundle_rel(&candidate, &stage)?;
        if let Some(issue) = staged.bundle_issue(&candidate, true, true, cancel)? {
            return Err(OchetosError::msg(issue));
        }

        let latest_installed = self.installed_bundles(cancel)?;
        if Self::sorted_bundles(name, &latest_installed)
            .first()
            .map(CubeBundle::id)
            != Some(current.id())
        {
            return Err(OchetosError::tr("core.cube.bundleVersionChanged"));
        }

        let local_ids: HashSet<String> = latest_installed.iter().map(CubeBundle::id).collect();
        let dependencies: Vec<CubeBundle> = downloaded
            .into_iter()
            .filter(|b| b.id() != candidate.id() && !local_ids.contains(&b.id()))
            .collect();
        if let Some(dep) = dependencies
            .iter()
            .find(|b| MANAGED_BUNDLE_NAMES.contains(&b.name.as_str()))
        {
            return Err(OchetosError::tr_args(
                "core.cube.confirmDependencyUpdate",
                &[&dep.name, &dep.version, name],
            ));
        }

        for dep in dependencies {
            let dep_rel = Self::staged_bundle_rel(&dep, &stage)?;
            cancel.check()?;
            Self::publish_bundle(&dep_rel, &stage, &registry)?;
        }
        cancel.check()?;
        Self::publish_bundle(&candidate_rel, &stage, &registry)?;
        Ok(())
    }

    pub fn restore_previous_bundle(
        &self,
        previous: &CubeBundle,
        replacing_current: &CubeBundle,
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<()> {
        let _lock = self.acquire_toolchain_lock()?;
        Self::require_supported_bundle(&replacing_current.name)?;
        if previous.name != replacing_current.name
            || !Self::is_newer_version(&replacing_current.version, &previous.version)
        {
            return Err(OchetosError::tr("core.cube.bundleVersionChanged"));
        }
        let installed =
            Self::sorted_bundles(&replacing_current.name, &self.installed_bundles(cancel)?);
        if installed.first().map(CubeBundle::id) != Some(replacing_current.id()) {
            return Err(OchetosError::tr("core.cube.bundleVersionChanged"));
        }
        let Some(replacement) = installed.iter().find(|b| b.id() == previous.id()).cloned() else {
            return Err(OchetosError::tr("core.cube.bundleVersionChanged"));
        };
        if installed
            .iter()
            .find(|b| b.version != replacing_current.version)
            .map(CubeBundle::id)
            != Some(previous.id())
        {
            return Err(OchetosError::tr_args(
                "core.cube.interveningBundleVersions",
                &[&previous.version],
            ));
        }
        if let Some(issue) =
            self.candidate_registry(&replacement)?
                .bundle_issue(&replacement, true, true, cancel)?
        {
            return Err(OchetosError::msg(issue));
        }
        if Self::sorted_bundles(&replacing_current.name, &self.installed_bundles(cancel)?)
            != installed
        {
            return Err(OchetosError::tr("core.cube.bundleVersionChanged"));
        }
        self.remove_bundle_versions(std::slice::from_ref(replacing_current), cancel, log)
    }

    pub fn remove_obsolete_bundles(
        &self,
        bundles: &[CubeBundle],
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<()> {
        if bundles.is_empty() {
            return Ok(());
        }
        let _lock = self.acquire_toolchain_lock()?;
        let requested: HashSet<String> = bundles.iter().map(CubeBundle::id).collect();
        let targets: Vec<CubeBundle> = self
            .tool_status(cancel)?
            .obsolete_bundles
            .into_iter()
            .filter(|b| requested.contains(&b.id()))
            .collect();
        self.remove_bundle_versions(&targets, cancel, log)
    }

    /// Removes the confirmed installed versions of a managed component bundle.
    ///
    /// Fails without removing anything if the bundle is not installed or if the
    /// installed version set no longer matches `expected`.
    pub fn uninstall_bundle(
        &self,
        name: &str,
        expected: &[CubeBundle],
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<()> {
        let _lock = self.acquire_toolchain_lock()?;
        Self::require_supported_bundle(name)?;
        if expected.iter().any(|b| b.name != name) {
            return Err(OchetosError::coded(
                ErrorCode::TargetChanged,
                "core.cube.bundleVersionChanged",
            ));
        }
        let targets: Vec<CubeBundle> = self
            .installed_bundles(cancel)?
            .into_iter()
            .filter(|b| b.name == name)
            .collect();
        if targets.is_empty() {
            return Err(OchetosError::coded(
                ErrorCode::ToolMissing,
                "core.cube.bundleNotInstalled",
            ));
        }
        let actual_ids: HashSet<String> = targets.iter().map(CubeBundle::id).collect();
        let expected_ids: HashSet<String> = expected.iter().map(CubeBundle::id).collect();
        if expected_ids.is_empty() || actual_ids != expected_ids {
            return Err(OchetosError::coded(
                ErrorCode::TargetChanged,
                "core.cube.bundleVersionChanged",
            ));
        }
        self.remove_bundle_versions(&targets, cancel, log)
    }

    /// Environment additions for an interactive shell using installed Ochetos tools.
    pub fn terminal_environment(
        &self,
        inherited: &HashMap<String, String>,
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<HashMap<String, String>> {
        let installed = self.installed_bundles(cancel)?;
        let names: HashSet<&str> = installed.iter().map(|b| b.name.as_str()).collect();
        let mut tools = vec![self.executable.clone()];
        for name in ["cmake", "ninja"] {
            if names.contains(name) {
                tools.push(self.resolved_executable(name, cancel, log)?);
            }
        }
        if let Some(gcc) = Self::sorted_bundles("gnu-tools-for-stm32", &installed)
            .first()
            .and_then(|b| b.path.as_ref())
            .map(|p| p.join("bin").join(exe_name("arm-none-eabi-gcc")))
        {
            tools.push(gcc);
        }

        let fallback_path = if cfg!(target_os = "macos") {
            "/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin"
        } else {
            ""
        };
        let base_path = inherited
            .get("PATH")
            .or_else(|| {
                inherited
                    .iter()
                    .find(|(k, _)| cfg!(target_os = "windows") && k.eq_ignore_ascii_case("PATH"))
                    .map(|(_, v)| v)
            })
            .map_or(fallback_path, String::as_str);

        let mut seen = HashSet::new();
        let unique_dirs: Vec<PathBuf> = tools
            .into_iter()
            .filter(|t| is_executable_file(t))
            .filter_map(|t| t.parent().map(Path::to_path_buf))
            .chain(std::env::split_paths(base_path))
            .filter(|d| seen.insert(d.clone()))
            .collect();

        let mut additions = HashMap::new();
        let joined =
            std::env::join_paths(&unique_dirs).map_err(|e| OchetosError::Io(e.to_string()))?;
        additions.insert("PATH".into(), joined.to_string_lossy().into_owned());
        for key in ["CUBE_BUNDLE_PATH", "CUBE_CACHE_PATH", "CUBE_LOG_PATH"] {
            if let Some(val) = self.process_environment.get(key) {
                additions.insert(key.into(), val.clone());
            }
        }
        Ok(additions)
    }

    pub(crate) fn build_runtime(&self, cancel: &CancelToken) -> Result<CubeBuildRuntime> {
        let status = self.tool_status_inner(false, cancel)?;
        if let Some(issue) = status.build_issue {
            return Err(OchetosError::msg(issue));
        }
        self.build_runtime_using(&status.build_bundles)
    }

    fn build_runtime_using(&self, bundles: &[CubeBundle]) -> Result<CubeBuildRuntime> {
        let mut path_dirs: Vec<PathBuf> = bundles
            .iter()
            .filter_map(|b| b.path.as_ref().map(|p| p.join("bin")))
            .collect();
        if let Some(existing) = self.process_environment.get("PATH") {
            path_dirs.extend(std::env::split_paths(existing));
        }

        let mut additions = HashMap::new();
        if let Ok(joined) = std::env::join_paths(&path_dirs) {
            additions.insert("PATH".into(), joined.to_string_lossy().into_owned());
        }

        for bundle in bundles {
            let Some(ref root) = bundle.path else {
                continue;
            };
            let Some(data) = ok_if_found(std::fs::read(root.join("CubeBundle.json")))? else {
                continue;
            };
            let def: BundleExportsJson =
                serde_json::from_slice(&data).map_err(|e| OchetosError::Io(e.to_string()))?;
            let root_str = root.to_string_lossy();
            for var_name in def.export.unwrap_or_default() {
                if var_name == "PATH" {
                    continue;
                }
                if let Some(serde_json::Value::String(val)) =
                    def.variables.as_ref().and_then(|v| v.get(&var_name))
                {
                    additions.insert(
                        var_name,
                        val.replace("${CUBE_BUNDLE_ROOT}", root_str.as_ref()),
                    );
                }
            }
        }

        let gcc_root = bundles
            .iter()
            .find(|b| b.name == "gnu-tools-for-stm32")
            .and_then(|b| b.path.as_ref());
        let gcc = gcc_root.map(|r| r.join("bin").join(exe_name("arm-none-eabi-gcc")));
        if let (Some(root), Some(gcc_path)) = (gcc_root, gcc.as_ref()) {
            let gxx = root.join("bin").join(exe_name("arm-none-eabi-g++"));
            additions.insert("ARM_GNU_ROOT".into(), root.to_string_lossy().into_owned());
            additions.insert(
                "ARM_GNU_GCC".into(),
                gcc_path.to_string_lossy().into_owned(),
            );
            additions.insert("CC".into(), gcc_path.to_string_lossy().into_owned());
            additions.insert("CXX".into(), gxx.to_string_lossy().into_owned());
        }

        // CMake applies this default only when the preset (including its parents)
        // does not select a generator. The managed tools are already on PATH.
        additions.insert("CMAKE_GENERATOR".into(), "Ninja".into());

        Ok(CubeBuildRuntime {
            cli: self.setting_environment(additions),
            gcc,
            bundles: bundles.to_vec(),
        })
    }

    fn resolved_executable(
        &self,
        name: &str,
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<PathBuf> {
        let data = self.resolve(name, cancel, log)?;
        serde_json::from_slice::<ResolvedCommand>(&data)
            .ok()
            .and_then(|cmd| cmd.executable().map(Path::to_path_buf))
            .ok_or_else(|| OchetosError::msg(Self::unavailable_command_message(name)))
    }

    fn newest_installed_bundle(
        &self,
        name: &str,
        cancel: &CancelToken,
    ) -> Result<Option<CubeBundle>> {
        Ok(Self::sorted_bundles(name, &self.installed_bundles(cancel)?)
            .into_iter()
            .next())
    }

    fn sorted_bundles(name: &str, bundles: &[CubeBundle]) -> Vec<CubeBundle> {
        let mut matched: Vec<CubeBundle> =
            bundles.iter().filter(|b| b.name == name).cloned().collect();
        matched
            .sort_by(|l, r| Self::compare_bundle(&r.version, &r.platform, &l.version, &l.platform));
        matched
    }

    fn isolated_registry(&self, path: &Path) -> Self {
        let mut map = HashMap::new();
        map.insert(
            "CUBE_BUNDLE_PATH".into(),
            path.to_string_lossy().into_owned(),
        );
        map.insert("CUBE_BUNDLE_PATH_EXTRA".into(), String::new());
        self.setting_environment(map)
    }

    fn candidate_registry(&self, bundle: &CubeBundle) -> Result<Self> {
        let Some(ref path) = bundle.path else {
            return Err(OchetosError::tr("core.cube.invalidBundleInfo"));
        };
        Ok(self.isolated_registry(path))
    }

    fn staged_bundle_rel(bundle: &CubeBundle, stage: &Path) -> Result<PathBuf> {
        let rel = Path::new(&bundle.name).join(&bundle.version);
        let expected = dunce::canonicalize(stage.join(&rel))
            .map_err(|_| OchetosError::tr("core.cube.invalidBundleInfo"))?;
        let actual = bundle
            .path
            .as_ref()
            .and_then(|p| dunce::canonicalize(p).ok())
            .ok_or_else(|| OchetosError::tr("core.cube.invalidBundleInfo"))?;
        if actual != expected {
            return Err(OchetosError::tr("core.cube.invalidBundleInfo"));
        }
        Ok(rel)
    }

    fn publish_bundle(rel_path: &Path, stage: &Path, registry: &Path) -> Result<()> {
        let destination = registry.join(rel_path);
        let parent = destination
            .parent()
            .ok_or_else(|| OchetosError::tr("core.cube.invalidBundleInfo"))?;
        std::fs::create_dir_all(parent)?;
        if std::fs::symlink_metadata(parent)?.file_type().is_symlink() {
            return Err(OchetosError::tr("core.cube.invalidBundleInfo"));
        }
        let source = stage.join(rel_path);
        exclusive_rename_dir(&source, &destination)
    }

    fn installed_bundles(&self, cancel: &CancelToken) -> Result<Vec<CubeBundle>> {
        let log = crate::command_runner::noop_log();
        let result = self.run(
            &["--json", "bundle", "list"],
            None,
            Some(Duration::from_secs(15)),
            cancel,
            &log,
        )?;
        result.require_success(&l10n::tr("core.cube.opListBundles"))?;
        let entries: Vec<InstalledBundleJson> =
            serde_json::from_str(&result.output).map_err(|e| OchetosError::Io(e.to_string()))?;
        let mut out = Vec::new();
        for entry in entries {
            if !Self::supports_platform(&entry.details.platform) {
                continue;
            }
            let p = PathBuf::from(&entry.path);
            if !p.is_absolute()
                || !Self::is_bundle_path_component(&entry.details.name)
                || !Self::is_bundle_path_component(&entry.details.version)
            {
                return Err(OchetosError::tr("core.cube.invalidBundleInfo"));
            }
            out.push(CubeBundle {
                name: entry.details.name,
                version: entry.details.version,
                platform: entry.details.platform,
                path: Some(p),
                installed: true,
            });
        }
        Ok(out)
    }

    fn bundle_issue(
        &self,
        bundle: &CubeBundle,
        check_ownership: bool,
        launch: bool,
        cancel: &CancelToken,
    ) -> Result<Option<String>> {
        let Some(ref raw_root) = bundle.path else {
            return Err(OchetosError::tr("core.cube.invalidBundleInfo"));
        };
        let root = dunce::canonicalize(raw_root)
            .map_err(|_| OchetosError::tr("core.cube.invalidBundleInfo"))?;

        if bundle.name == "gnu-tools-for-stm32" {
            for tool in ["arm-none-eabi-gcc", "arm-none-eabi-g++"] {
                let path = root.join("bin").join(exe_name(tool));
                if !Self::usable_executable(&path, Some(&root)) {
                    return Ok(Some(l10n::tr("core.cube.compilerUnavailable")));
                }
                if launch
                    && let Err(err) =
                        Self::probe_startup(&path, &[], &self.process_environment, cancel)
                {
                    return Ok(Some(err.to_string()));
                }
            }
            return Ok(None);
        }

        let log = crate::command_runner::noop_log();
        let data = match self.resolve(&bundle.name, cancel, &log) {
            Ok(d) => d,
            Err(OchetosError::Cancelled) => return Err(OchetosError::Cancelled),
            Err(err) => return Ok(Some(err.to_string())),
        };
        let resolved: ResolvedCommand = serde_json::from_slice(&data)
            .map_err(|_| OchetosError::tr("core.cube.invalidBundleInfo"))?;
        let owner_ok = !check_ownership
            || resolved
                .bundle
                .as_ref()
                .is_some_and(|o| o.name == bundle.name && o.version == bundle.version);
        let Some(exe_path) = resolved.executable() else {
            return Ok(Some(Self::unavailable_command_message(&bundle.name)));
        };
        if !owner_ok || !Self::usable_executable(exe_path, check_ownership.then_some(&root)) {
            return Ok(Some(Self::unavailable_command_message(&bundle.name)));
        }

        if launch {
            let mut env = self.process_environment.clone();
            if let Some(exported) = resolved.exported.as_ref() {
                env.extend(exported.iter().map(|(k, v)| (k.clone(), v.clone())));
            }
            let extra_args: Vec<&str> = resolved.command[1..].iter().map(String::as_str).collect();
            if let Err(err) = Self::probe_startup(exe_path, &extra_args, &env, cancel) {
                return Ok(Some(err.to_string()));
            }
        }
        Ok(None)
    }

    fn usable_executable(path: &Path, inside_root: Option<&Path>) -> bool {
        is_executable_file(path) && inside_root.is_none_or(|root| path_is_contained(path, root))
    }

    fn probe_startup(
        path: &Path,
        arguments: &[&str],
        environment: &HashMap<String, String>,
        cancel: &CancelToken,
    ) -> Result<()> {
        let mut args = arguments.to_vec();
        args.push("--version");
        let log = crate::command_runner::noop_log();
        let result = CommandRunner::new().run(
            path,
            &args,
            None,
            Some(environment),
            Some(Duration::from_secs(10)),
            cancel,
            &log,
        )?;
        let file_name = path
            .file_name()
            .map_or_default(|n| n.to_string_lossy().into_owned());
        result.require_success(&l10n::tr_args(
            "core.cube.opVerifyBundleExecutable",
            &[&file_name],
        ))
    }

    fn remove_bundle_versions(
        &self,
        bundles: &[CubeBundle],
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<()> {
        let mut seen = HashSet::new();
        let identifiers: Vec<String> = bundles
            .iter()
            .map(|b| format!("{}@{}", b.name, b.version))
            .filter(|id| seen.insert(id.clone()))
            .collect();
        if identifiers.is_empty() {
            return Ok(());
        }
        let joined = identifiers.join(", ");
        let msg = l10n::tr_args("core.cube.removingBundleVersionsLog", &[&joined]);
        log(&format!("{msg}\n"));

        let mut args = vec!["bundle", "remove", "--yes"];
        args.extend(identifiers.iter().map(String::as_str));
        let result = self.run(&args, None, Some(Duration::from_mins(1)), cancel, log)?;
        result.require_success(&l10n::tr("core.cube.opRemoveBundles"))
    }

    fn unavailable_command_message(command: &str) -> String {
        l10n::tr_args("core.cube.commandUnavailable", &[command])
    }

    fn require_supported_bundle(name: &str) -> Result<()> {
        if MANAGED_BUNDLE_NAMES.contains(&name) {
            Ok(())
        } else {
            Err(OchetosError::coded_args(
                ErrorCode::InvalidArgs,
                "core.cube.unsupportedBundle",
                &[name],
            ))
        }
    }

    fn missing_bundle_message(name: &str) -> String {
        if name == PROGRAMMER_BUNDLE_NAME {
            l10n::tr("core.cube.missingProgrammerBundle")
        } else {
            Self::missing_build_bundles_message(&[name])
        }
    }

    fn missing_build_bundles_message(names: &[&str]) -> String {
        let joined = names.join(", ");
        l10n::tr_args("core.cube.missingBuildBundles", &[&joined])
    }

    const fn host_platform() -> &'static str {
        if cfg!(target_os = "macos") {
            "aarch64-darwin"
        } else {
            "x86_64-windows"
        }
    }

    fn supports_platform(platform: &str) -> bool {
        if cfg!(target_os = "macos") {
            matches!(platform, "aarch64-darwin" | "darwin" | "all")
        } else {
            matches!(
                platform,
                "x86_64-windows" | "x86_64-win32" | "windows" | "win32" | "all"
            ) || (cfg!(target_arch = "aarch64") && platform == "aarch64-windows")
        }
    }

    fn is_bundle_path_component(component: &str) -> bool {
        !component.is_empty()
            && component != "."
            && component != ".."
            && component
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'+' | b'-' | b'_'))
    }

    fn compare_bundle(
        left_version: &str,
        left_platform: &str,
        right_version: &str,
        right_platform: &str,
    ) -> Ordering {
        numeric_compare(left_version, right_version).then_with(|| {
            Self::platform_rank(left_platform).cmp(&Self::platform_rank(right_platform))
        })
    }

    fn platform_rank(platform: &str) -> u8 {
        #[cfg(all(target_os = "windows", target_arch = "aarch64"))]
        if platform == "aarch64-windows" {
            return 4;
        }
        if platform == Self::host_platform() {
            3
        } else if matches!(platform, "darwin" | "windows" | "win32" | "x86_64-win32") {
            2
        } else {
            1
        }
    }
}

/// Natural numeric version ordering (`"10.0"` > `"2.1"`).
#[must_use]
pub fn numeric_compare(left: &str, right: &str) -> Ordering {
    let mut lb = left.as_bytes();
    let mut rb = right.as_bytes();
    while !lb.is_empty() && !rb.is_empty() {
        let l_digit = lb[0].is_ascii_digit();
        let r_digit = rb[0].is_ascii_digit();
        if l_digit && r_digit {
            let l_end = lb
                .iter()
                .position(|b| !b.is_ascii_digit())
                .unwrap_or(lb.len());
            let r_end = rb
                .iter()
                .position(|b| !b.is_ascii_digit())
                .unwrap_or(rb.len());
            let l_trim = lb[..l_end].iter().position(|&b| b != b'0').unwrap_or(l_end);
            let r_trim = rb[..r_end].iter().position(|&b| b != b'0').unwrap_or(r_end);
            let ord = (l_end - l_trim)
                .cmp(&(r_end - r_trim))
                .then_with(|| lb[l_trim..l_end].cmp(&rb[r_trim..r_end]))
                .then_with(|| l_end.cmp(&r_end));
            if ord != Ordering::Equal {
                return ord;
            }
            lb = &lb[l_end..];
            rb = &rb[r_end..];
        } else {
            let ord = lb[0].cmp(&rb[0]);
            if ord != Ordering::Equal {
                return ord;
            }
            lb = &lb[1..];
            rb = &rb[1..];
        }
    }
    lb.len().cmp(&rb.len())
}

#[cfg(target_os = "macos")]
fn exclusive_rename_dir(source: &Path, destination: &Path) -> Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    const RENAME_EXCL: u32 = 0x0000_0004;
    unsafe extern "C" {
        fn renamex_np(
            from: *const libc::c_char,
            to: *const libc::c_char,
            flags: libc::c_uint,
        ) -> libc::c_int;
    }
    let src_c = CString::new(source.as_os_str().as_bytes())
        .map_err(|_| OchetosError::tr("core.cube.invalidBundleInfo"))?;
    let dst_c = CString::new(destination.as_os_str().as_bytes())
        .map_err(|_| OchetosError::tr("core.cube.invalidBundleInfo"))?;
    // SAFETY: Valid NUL-terminated paths; RENAME_EXCL prevents overwriting existing destination.
    let rc = unsafe { renamex_np(src_c.as_ptr(), dst_c.as_ptr(), RENAME_EXCL) };
    if rc == 0 {
        Ok(())
    } else {
        Err(OchetosError::Io(
            std::io::Error::last_os_error().to_string(),
        ))
    }
}

#[cfg(target_os = "windows")]
fn exclusive_rename_dir(source: &Path, destination: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    let src_w: Vec<u16> = source
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let dst_w: Vec<u16> = destination
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // Flags = 0 ensures MoveFileExW fails atomically if `destination` already exists.
    let ok = unsafe { MoveFileExW(src_w.as_ptr(), dst_w.as_ptr(), 0) };
    if ok != 0 {
        Ok(())
    } else {
        Err(OchetosError::Io(
            std::io::Error::last_os_error().to_string(),
        ))
    }
}

#[derive(Deserialize)]
struct BundleDetailsJson {
    name: String,
    version: String,
    platform: String,
}

#[derive(Deserialize)]
struct InstalledBundleJson {
    path: String,
    details: BundleDetailsJson,
}

#[derive(Deserialize)]
struct OnlineBundleJson {
    packed_size: Option<i64>,
    details: BundleDetailsJson,
}

#[derive(Deserialize)]
struct BundleExportsJson {
    variables: Option<HashMap<String, serde_json::Value>>,
    export: Option<Vec<String>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_version_comparison_orders_multi_digit_components() {
        assert!(CubeCLI::is_newer_version("2.10.0", "2.2.9"));
        assert!(!CubeCLI::is_newer_version("1.2.3", "1.2.3"));
        assert_eq!(CubeCLI::major_version("14.3.1+st1"), Some(14));
    }
}
