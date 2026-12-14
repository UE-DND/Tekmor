use crate::command_runner::{CancelToken, CommandRunner, ToolLog};
use crate::cube_bundles::{CubeBuildRuntime, CubeBundle, numeric_compare};
use crate::cube_cli::{CubeCLI, ResolvedCommand};
use crate::cube_installation::{
    atomic_write_bytes, exe_name, is_executable_file, is_strict_subpath, path_is_contained,
    sha256_file,
};
use crate::error::{Result, TekmorError, ok_if_found};
use crate::l10n;
use crate::project::{CMakeSettings, ProjectConfiguration};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Validated `CMake` build configuration and discovered executable targets.
#[derive(Clone, Debug)]
pub struct BuildSelection {
    pub targets: Vec<String>,
    pub directory: PathBuf,
    artifacts: HashMap<String, PathBuf>,
    project: PathBuf,
    cli: CubeCLI,
}

/// How a target scan uses the project's cached `CMake` configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigureMode {
    PreferCached,
    Normal,
    Fresh,
}

/// Read-only `CMake` configure, File API v1 discovery, isolated build, and scoped cache cleanup.
#[derive(Clone, Debug)]
pub struct CMakeBuild {
    cache: PathBuf,
}

impl Default for CMakeBuild {
    fn default() -> Self {
        Self::new(Self::default_cache())
    }
}

impl CMakeBuild {
    const PRESET_FILENAMES: [&'static str; 2] = ["CMakePresets.json", "CMakeUserPresets.json"];
    const OWNERSHIP_FILE: &'static str = ".tekmor-project";

    #[must_use]
    pub fn default_cache() -> PathBuf {
        directories::BaseDirs::new().map_or_else(
            || PathBuf::from("Builds"),
            |d| {
                if cfg!(target_os = "macos") {
                    d.cache_dir().join("Tekmor").join("Builds")
                } else {
                    d.data_local_dir()
                        .join("Tekmor")
                        .join("Cache")
                        .join("Builds")
                }
            },
        )
    }

    pub fn new(cache: impl Into<PathBuf>) -> Self {
        Self {
            cache: cache.into(),
        }
    }

    /// Read the local suggestions without running `CMake` or writing into the project.
    /// The managed `CMake` invocation later resolves includes and conditions.
    pub fn project_presets(project: &Path) -> Result<Vec<String>> {
        #[derive(Deserialize)]
        struct Presets {
            #[serde(default, rename = "configurePresets")]
            configure: Vec<Preset>,
        }
        #[derive(Deserialize)]
        struct Preset {
            name: String,
            #[serde(default)]
            hidden: bool,
        }
        match project.join("CMakeLists.txt").metadata() {
            Ok(meta) if meta.is_file() => {}
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => return Err(TekmorError::tr("error.noCMakeLists")),
        }
        let mut names = Vec::new();
        for file in Self::PRESET_FILENAMES {
            let Some(parsed): Option<Presets> = load_optional_json(&project.join(file))? else {
                continue;
            };
            names.extend(
                parsed
                    .configure
                    .into_iter()
                    .filter(|p| !p.hidden)
                    .map(|p| p.name),
            );
        }
        Ok(Self::sorted_presets(&names))
    }

    #[must_use]
    pub fn sorted_presets(names: &[String]) -> Vec<String> {
        let mut unique: Vec<String> = names
            .iter()
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        unique.sort_by(|left, right| {
            (left != "Debug")
                .cmp(&(right != "Debug"))
                .then_with(|| {
                    numeric_compare(&left.to_ascii_lowercase(), &right.to_ascii_lowercase())
                })
                .then_with(|| left.cmp(right))
        });
        unique
    }

    #[must_use]
    pub fn select_preset(
        names: &[String],
        options: &CMakeSettings,
        choose_default: bool,
    ) -> (Vec<String>, Option<String>) {
        let sorted = Self::sorted_presets(names);
        let default_preset = if choose_default && options.toolchain_file.is_none() {
            sorted.first().cloned()
        } else {
            None
        };
        let selected = options.configure_preset.clone().or(default_preset);
        (sorted, selected)
    }

    #[must_use]
    pub fn select_target(
        selected: Option<&str>,
        targets: &[String],
        replace_missing: bool,
    ) -> Option<String> {
        if let Some(sel) = selected
            && targets.iter().any(|t| t == sel)
        {
            return Some(sel.to_string());
        }
        if targets.len() == 1 && (selected.is_none() || replace_missing) {
            return targets.first().cloned();
        }
        None
    }

    #[expect(clippy::too_many_arguments)]
    pub fn discover_targets(
        &self,
        project: &Path,
        configuration: &ProjectConfiguration,
        cli: &CubeCLI,
        mode: ConfigureMode,
        choose_default_preset: bool,
        cancel: &CancelToken,
        log: &ToolLog,
        did_list_presets: impl FnOnce(&[String], Option<&str>),
        will_configure: impl FnOnce(),
    ) -> Result<Option<BuildSelection>> {
        let names = self.presets(project, cli, cancel, log)?;
        cancel.check()?;
        let (sorted_presets, selected_preset) =
            Self::select_preset(&names, &configuration.cmake, choose_default_preset);
        did_list_presets(&sorted_presets, selected_preset.as_deref());

        let mut resolved = configuration.clone();
        resolved.cmake.configure_preset = selected_preset;
        resolved.cmake.validate_configure_preset(&sorted_presets)?;
        resolved.validate()?;

        if resolved.cmake.configure_preset.is_none() && resolved.cmake.toolchain_file.is_none() {
            return Ok(None);
        }

        will_configure();
        let selection = self.configure(
            project,
            &resolved.cmake,
            cli,
            mode == ConfigureMode::Fresh,
            mode == ConfigureMode::PreferCached,
            cancel,
            log,
        )?;
        Ok(Some(selection))
    }

    pub fn presets(
        &self,
        project: &Path,
        cli: &CubeCLI,
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<Vec<String>> {
        let has_presets = Self::PRESET_FILENAMES
            .iter()
            .any(|name| project.join(name).exists());
        if !has_presets {
            return Ok(Vec::new());
        }
        let result = cli.run(
            &["cmake", "--list-presets=configure"],
            Some(project),
            None,
            cancel,
            log,
        )?;
        result.require_success(&l10n::tr("core.cmake.opListPresets"))?;
        let mut out = Vec::new();
        for line in result.output.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix('"')
                && let Some(end) = rest.find('"')
            {
                out.push(rest[..end].to_string());
            }
        }
        Ok(out)
    }

    fn preset_generator(project: &Path, selected: &str) -> Result<Option<String>> {
        #[derive(Deserialize)]
        struct Presets {
            #[serde(default, rename = "configurePresets")]
            configure: Vec<Preset>,
        }
        #[derive(Deserialize)]
        struct Preset {
            name: String,
            #[serde(default)]
            generator: Option<String>,
        }

        for filename in Self::PRESET_FILENAMES {
            let Some(presets): Option<Presets> = load_optional_json(&project.join(filename))?
            else {
                continue;
            };
            if let Some(preset) = presets.configure.into_iter().find(|p| p.name == selected) {
                return Ok(preset.generator);
            }
        }
        Ok(None)
    }

    #[expect(clippy::too_many_arguments)]
    pub fn configure(
        &self,
        project: &Path,
        options: &CMakeSettings,
        cli: &CubeCLI,
        fresh: bool,
        prefer_cached: bool,
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<BuildSelection> {
        let project = dunce::canonicalize(project)?;
        let toolchain = if options.configure_preset.is_some() {
            None
        } else {
            let Some(ref rel) = options.toolchain_file else {
                return Err(TekmorError::tr("core.cmake.missingPresetAndToolchain"));
            };
            if !ProjectConfiguration::is_relative(rel) {
                return Err(TekmorError::tr("core.cmake.missingPresetAndToolchain"));
            }
            Some(project.join(rel))
        };

        let runtime = cli.build_runtime(cancel)?;
        let directory = self.build_directory(
            &project,
            options,
            toolchain.as_deref(),
            &runtime,
            cancel,
            log,
        )?;
        cancel.check()?;

        std::fs::create_dir_all(&self.cache)?;
        let cache_root = dunce::canonicalize(&self.cache)?;
        let dir_name = directory
            .file_name()
            .ok_or_else(|| TekmorError::tr("core.cmake.invalidCacheDirectory"))?;
        let expected_dir = cache_root.join(dir_name);

        let api = directory.join(".cmake").join("api").join("v1");
        let reply = api.join("reply");
        let query = api.join("query");
        let input_stamp = reply.join(".tekmor-inputs");

        if dunce::canonicalize(&directory).is_ok_and(|d| d != expected_dir) {
            return Err(TekmorError::tr("core.cmake.invalidCacheDirectory"));
        }

        if prefer_cached
            && !fresh
            && Self::cached_project_path(&directory)?
                .is_some_and(|cached| paths_equal(&cached, &project))
            && let Ok(cached_stamp) = std::fs::read(&input_stamp)
            && let Ok(Some(index)) = Self::file_api_index(&reply)
            && Self::input_fingerprint(&index, &reply, &project, None, cancel)
                .ok()
                .flatten()
                .as_deref()
                == Some(cached_stamp.as_slice())
        {
            return Self::selection(&index.model, &reply, &project, &directory, &runtime);
        }

        cancel.check()?;
        std::fs::create_dir_all(&query)?;
        if !path_is_contained(&query, &directory) {
            return Err(TekmorError::tr("core.cmake.invalidCacheDirectory"));
        }
        atomic_write_bytes(
            &directory.join(Self::OWNERSHIP_FILE),
            project.to_string_lossy().as_bytes(),
        )?;
        for req in ["codemodel-v2", "toolchains-v1", "cmakeFiles-v1"] {
            atomic_write_bytes(&query.join(req), b"")?;
        }
        if reply.exists() {
            std::fs::remove_dir_all(&reply)?;
        }

        let mut base_args: Vec<String> = vec![
            "-S".into(),
            project.to_string_lossy().into_owned(),
            "-B".into(),
            directory.to_string_lossy().into_owned(),
        ];
        if let Some(ref gcc) = runtime.gcc
            && let Some(gcc_root) = gcc.parent().and_then(Path::parent)
        {
            base_args.push(format!(
                "-DARM_GNU_ROOT:PATH={}",
                gcc_root.to_string_lossy()
            ));
            base_args.push(format!("-DARM_GNU_GCC:FILEPATH={}", gcc.to_string_lossy()));
        }
        if let Some(ref preset) = options.configure_preset {
            base_args.insert(0, preset.clone());
            base_args.insert(0, "--preset".into());
        } else if let Some(ref tc) = toolchain {
            base_args.extend([
                "-G".into(),
                "Ninja".into(),
                "--toolchain".into(),
                tc.to_string_lossy().into_owned(),
                format!("-DCMAKE_BUILD_TYPE={}", options.build_type.as_str()),
            ]);
        }

        let generator = if let Some(preset) = options.configure_preset.as_deref() {
            Self::preset_generator(&project, preset)?
        } else {
            Some("Ninja".into())
        };
        if generator.as_deref() == Some("Ninja") {
            let resolved = runtime.cli.resolve("ninja", cancel, log)?;
            let command: ResolvedCommand =
                serde_json::from_slice(&resolved).map_err(|e| TekmorError::Io(e.to_string()))?;
            let ninja = command
                .executable()
                .ok_or_else(|| TekmorError::tr("core.cube.invalidCommandInfo"))?;
            base_args.push(format!(
                "-DCMAKE_MAKE_PROGRAM:FILEPATH={}",
                ninja.to_string_lossy()
            ));
        }

        let configure_op = l10n::tr("core.cmake.opConfigure");
        let run_configure = |cmd_args: &[String]| -> Result<IndexedModel> {
            let mut full = vec!["cmake"];
            for a in cmd_args {
                full.push(a);
            }
            let res = runtime.cli.run(&full, Some(&project), None, cancel, log)?;
            res.require_success(&configure_op)?;
            Self::require_file_api_index(&reply)
        };

        let configure_started = SystemTime::now();
        let mut first_args = Vec::new();
        if fresh {
            first_args.push("--fresh".into());
        }
        first_args.extend(base_args.iter().cloned());
        let mut index = run_configure(&first_args)?;

        if index_generator(&index.model)? == "Unix Makefiles" {
            let make = CubeCLI::detect_system_make(runtime.cli.process_environment(), cancel)?;
            if !make.available {
                return Err(TekmorError::msg(
                    make.detail
                        .unwrap_or_else(|| l10n::tr("core.cube.makeUnavailable")),
                ));
            }
            if reply.exists() {
                std::fs::remove_dir_all(&reply)?;
            }
            let mut make_args = base_args.clone();
            make_args.push(format!(
                "-DCMAKE_MAKE_PROGRAM:FILEPATH={}",
                make.path.to_string_lossy()
            ));
            index = run_configure(&make_args)?;
        }

        let selection = Self::selection(&index.model, &reply, &project, &directory, &runtime)?;
        if path_is_contained(&reply, &directory)
            && let Some(stamp) =
                Self::input_fingerprint(&index, &reply, &project, Some(configure_started), cancel)?
        {
            atomic_write_bytes(&input_stamp, &stamp)?;
        }
        cancel.check()?;
        Ok(selection)
    }

    pub fn build(
        &self,
        target: &str,
        selection: &BuildSelection,
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<PathBuf> {
        let Some(artifact) = (!target.starts_with('-'))
            .then(|| selection.artifacts.get(target))
            .flatten()
        else {
            return Err(TekmorError::tr("core.cmake.selectTarget"));
        };
        let jobs = std::thread::available_parallelism()
            .map_or(4, |n| n.get().min(8))
            .to_string();
        let dir_str = selection.directory.to_string_lossy().into_owned();
        let result = selection.cli.run(
            &[
                "cmake",
                "--build",
                &dir_str,
                "--target",
                target,
                "--parallel",
                &jobs,
            ],
            Some(&selection.project),
            None,
            cancel,
            log,
        )?;
        result.require_success(&l10n::tr_args("core.cmake.opBuild", &[target]))?;

        if path_is_contained(artifact, &selection.directory)
            && std::fs::metadata(artifact).is_ok_and(|m| m.is_file())
        {
            return Ok(artifact.clone());
        }
        Err(TekmorError::tr_args(
            "core.cmake.artifactNotFound",
            &[target],
        ))
    }

    /// Removes identified build directories belonging to `project` from Tekmor's cache.
    pub fn clean_cache(&self, project: &Path, cancel: &CancelToken) -> Result<()> {
        let Some(root) = ok_if_found(dunce::canonicalize(&self.cache))? else {
            return Ok(());
        };
        let project_canon = dunce::canonicalize(project)?;
        let Some(entries) = ok_if_found(std::fs::read_dir(&root))? else {
            return Ok(());
        };

        for entry in entries {
            cancel.check()?;
            let entry = entry?;
            let path = entry.path();
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if name_str.len() != 64
                || !name_str
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            {
                continue;
            }
            let meta = std::fs::symlink_metadata(&path)?;
            if !meta.is_dir() || meta.file_type().is_symlink() {
                continue;
            }
            if Self::cached_project_path(&path)?
                .is_some_and(|cached| paths_equal(&cached, &project_canon))
            {
                std::fs::remove_dir_all(&path)?;
            }
        }
        Ok(())
    }

    fn cached_project_path(directory: &Path) -> Result<Option<PathBuf>> {
        const PREFIX: &str = "CMAKE_HOME_DIRECTORY:INTERNAL=";
        if let Some(path) = ok_if_found(std::fs::read_to_string(
            directory.join(Self::OWNERSHIP_FILE),
        ))? && !path.is_empty()
        {
            return Ok(Some(PathBuf::from(path)));
        }
        let Some(contents) =
            ok_if_found(std::fs::read_to_string(directory.join("CMakeCache.txt")))?
        else {
            return Ok(None);
        };
        Ok(contents
            .lines()
            .find_map(|line| line.strip_prefix(PREFIX))
            .map(PathBuf::from))
    }

    fn file_api_index(reply: &Path) -> Result<Option<IndexedModel>> {
        let Some(entries) = ok_if_found(std::fs::read_dir(reply))? else {
            return Ok(None);
        };
        let mut names: Vec<String> = entries
            .filter_map(std::result::Result::ok)
            .filter_map(|e| {
                let s = e.file_name().to_string_lossy().into_owned();
                (s.starts_with("index-")
                    && Path::new(&s)
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("json")))
                .then_some(s)
            })
            .collect();
        names.sort_by(|a, b| b.cmp(a));
        let Some(name) = names.into_iter().next() else {
            return Ok(None);
        };
        let model: IndexJson = load_json(&Self::json_file(&name, reply)?)?;
        Ok(Some(IndexedModel { name, model }))
    }

    fn require_file_api_index(reply: &Path) -> Result<IndexedModel> {
        Self::file_api_index(reply)?.ok_or_else(|| TekmorError::tr("core.cmake.missingFileAPI"))
    }

    fn input_fingerprint(
        index: &IndexedModel,
        reply: &Path,
        project: &Path,
        unchanged_since: Option<SystemTime>,
        cancel: &CancelToken,
    ) -> Result<Option<Vec<u8>>> {
        let Some(reference) = index.model.reply.get("cmakeFiles-v1") else {
            return Ok(None);
        };
        let model: ConfigureInputsJson = load_json(&Self::json_file(&reference.json_file, reply)?)?;
        let minor = model
            .version
            .get("minor")
            .and_then(serde_json::Value::as_i64)
            .ok_or_else(|| TekmorError::Io("missing cmakeFiles version.minor".into()))?;
        if minor < 1
            || model
                .globs_dependent
                .as_ref()
                .is_some_and(|g| !g.is_empty())
            || model.inputs.is_empty()
            || Self::uses_included_presets(project)?
        {
            return Ok(None);
        }

        let mut hasher = Sha256::new();
        hasher.update(index.name.as_bytes());
        for input in &model.inputs {
            cancel.check()?;
            let input_path = Path::new(&input.path);
            let candidate = if input_path.is_absolute() {
                input_path.to_path_buf()
            } else {
                project.join(input_path)
            };
            let Ok(resolved) = dunce::canonicalize(&candidate) else {
                return Ok(None);
            };
            let Ok(meta) = std::fs::metadata(&resolved) else {
                return Ok(None);
            };
            if !meta.is_file() {
                return Ok(None);
            }
            if let Some(since) = unchanged_since
                && input.is_generated != Some(true)
                && !meta.modified().is_ok_and(|m| m <= since)
            {
                return Ok(None);
            }
            let digest = sha256_file(&resolved, cancel)?;
            hasher.update(b"\0");
            hasher.update(resolved.to_string_lossy().as_bytes());
            hasher.update(b"\0");
            hasher.update(digest.as_bytes());
        }
        Ok(Some(hasher.finalize().to_vec()))
    }

    fn uses_included_presets(project: &Path) -> Result<bool> {
        for filename in Self::PRESET_FILENAMES {
            let Some(val): Option<serde_json::Value> = load_optional_json(&project.join(filename))?
            else {
                continue;
            };
            if val
                .get("include")
                .and_then(serde_json::Value::as_array)
                .is_some_and(|inc| !inc.is_empty())
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn selection(
        index: &IndexJson,
        reply: &Path,
        project: &Path,
        directory: &Path,
        runtime: &CubeBuildRuntime,
    ) -> Result<BuildSelection> {
        let generator = index_generator(index)?;
        if !matches!(generator, "Unix Makefiles" | "Ninja") {
            return Err(TekmorError::tr_args(
                "core.cmake.unsupportedGenerator",
                &[generator],
            ));
        }
        let toolchains_ref = index
            .reply
            .get("toolchains-v1")
            .ok_or_else(|| TekmorError::tr("core.cmake.missingToolchains"))?;
        Self::validate_compilers(
            &Self::json_file(&toolchains_ref.json_file, reply)?,
            &runtime.bundles,
        )?;

        let codemodel_ref = index
            .reply
            .get("codemodel-v2")
            .ok_or_else(|| TekmorError::tr("core.cmake.missingCodeModel"))?;
        let model: serde_json::Value =
            load_json(&Self::json_file(&codemodel_ref.json_file, reply)?)?;

        let mut artifacts = HashMap::new();
        if let Some(targets_val) = model.pointer("/configurations/0/targets") {
            let targets: Vec<CodeModelTargetJson> = serde_json::from_value(targets_val.clone())
                .map_err(|e| TekmorError::Io(e.to_string()))?;
            for target in &targets {
                let def: serde_json::Value =
                    load_json(&Self::json_file(&target.json_file, reply)?)?;
                if def.get("type").and_then(serde_json::Value::as_str) == Some("EXECUTABLE")
                    && let Some(art_str) = def
                        .pointer("/artifacts/0/path")
                        .and_then(serde_json::Value::as_str)
                {
                    let art_path = Path::new(art_str);
                    let resolved = if art_path.is_absolute() {
                        art_path.to_path_buf()
                    } else {
                        directory.join(art_path)
                    };
                    if !is_lexically_contained(&resolved, directory) {
                        return Err(TekmorError::tr_args(
                            "core.cmake.artifactOutsideBuildDir",
                            &[&target.name],
                        ));
                    }
                    artifacts.insert(target.name.clone(), resolved);
                }
            }
        }
        if artifacts.is_empty() {
            return Err(TekmorError::tr("core.cmake.noExecutableTargets"));
        }

        let mut targets: Vec<String> = artifacts.keys().cloned().collect();
        targets.sort();

        Ok(BuildSelection {
            targets,
            directory: directory.to_path_buf(),
            artifacts,
            project: project.to_path_buf(),
            cli: runtime.cli.clone(),
        })
    }

    fn build_directory(
        &self,
        project: &Path,
        options: &CMakeSettings,
        toolchain: Option<&Path>,
        runtime: &CubeBuildRuntime,
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<PathBuf> {
        let mut identity = vec![
            project.to_string_lossy().into_owned(),
            options.configure_preset.clone().unwrap_or_default(),
            options.toolchain_file.clone().unwrap_or_default(),
            if options.configure_preset.is_none() {
                options.build_type.as_str().to_string()
            } else {
                String::new()
            },
            runtime.cli.executable.to_string_lossy().into_owned(),
            runtime.cli.version(cancel, log)?,
        ];

        let resolved_cmake = runtime.cli.resolve("cmake", cancel, log)?;
        let parsed: serde_json::Value =
            serde_json::from_slice(&resolved_cmake).map_err(|e| TekmorError::Io(e.to_string()))?;
        identity.push(canonical_json(&parsed));

        for b in &runtime.bundles {
            identity.push(format!(
                "{}|{}",
                b.id(),
                b.path
                    .as_ref()
                    .map_or_else(String::new, |p| p.to_string_lossy().into_owned())
            ));
        }
        identity.extend(Self::build_program_identity(
            runtime.cli.process_environment(),
            cancel,
        )?);

        for name in Self::PRESET_FILENAMES {
            let file = project.join(name);
            if file.exists() {
                identity.push(sha256_file(&file, cancel)?);
            }
        }
        if let Some(tc) = toolchain {
            match sha256_file(tc, cancel) {
                Ok(digest) => identity.push(digest),
                Err(TekmorError::Io(_)) if !tc.exists() => {
                    let display = options.toolchain_file.clone().unwrap_or_else(|| {
                        tc.file_name()
                            .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
                    });
                    return Err(TekmorError::tr_args(
                        "core.cmake.toolchainNotFound",
                        &[&display],
                    ));
                }
                Err(e) => return Err(e),
            }
        }

        let mut hasher = Sha256::new();
        hasher.update(identity.join("\0").as_bytes());
        let key = hex::encode(hasher.finalize());
        Ok(self.cache.join(key))
    }

    fn build_program_identity(
        environment: &HashMap<String, String>,
        cancel: &CancelToken,
    ) -> Result<Vec<String>> {
        let dirs: Vec<PathBuf> = environment
            .get("PATH")
            .map_or_else(Vec::new, |p| std::env::split_paths(p).collect());
        let mut identity = Vec::new();
        let log = crate::command_runner::noop_log();

        for name in ["make", "ninja"] {
            let candidates: Vec<PathBuf> = if name == "make" {
                CubeCLI::make_candidates(environment)
            } else {
                dirs.iter().map(|d| d.join(exe_name(name))).collect()
            };

            let Some(executable) = candidates.into_iter().find(|p| is_executable_file(p)) else {
                continue;
            };
            let res = CommandRunner::new().run(
                &executable,
                &["--version"],
                None,
                Some(environment),
                Some(Duration::from_secs(10)),
                cancel,
                &log,
            )?;
            if name == "make" && !res.succeeded() {
                continue;
            }
            res.require_success(name)?;
            let canon = dunce::canonicalize(&executable).unwrap_or(executable);
            identity.extend([
                name.to_string(),
                canon.to_string_lossy().into_owned(),
                res.output,
            ]);
        }
        Ok(identity)
    }

    fn validate_compilers(file: &Path, bundles: &[CubeBundle]) -> Result<()> {
        let model: serde_json::Value = load_json(file)?;
        let toolchains = model
            .get("toolchains")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| TekmorError::Io("missing toolchains array".into()))?;
        let paths: Vec<&str> = toolchains
            .iter()
            .filter_map(|t| {
                t.pointer("/compiler/path")
                    .and_then(serde_json::Value::as_str)
            })
            .collect();
        if paths.is_empty() {
            return Err(TekmorError::tr("core.cmake.compilerMissing"));
        }
        let all_inside = paths.iter().all(|compiler_path| {
            let p = Path::new(compiler_path);
            bundles.iter().any(|b| {
                b.path
                    .as_ref()
                    .is_some_and(|root| path_is_contained(p, root))
            })
        });
        if !all_inside {
            return Err(TekmorError::tr("core.cmake.compilerOutsideCube"));
        }
        Ok(())
    }

    fn json_file(filename: &str, directory: &Path) -> Result<PathBuf> {
        let candidate = directory.join(filename);
        if !is_lexically_contained(&candidate, directory) {
            return Err(TekmorError::tr("core.cmake.fileAPIOutsideDir"));
        }
        Ok(candidate)
    }
}

fn paths_equal(a: &Path, b: &Path) -> bool {
    let ca = dunce::canonicalize(a).unwrap_or_else(|_| a.to_path_buf());
    let cb = dunce::canonicalize(b).unwrap_or_else(|_| b.to_path_buf());
    if cfg!(target_os = "windows") {
        ca.to_string_lossy()
            .eq_ignore_ascii_case(&cb.to_string_lossy())
    } else {
        ca == cb
    }
}

fn is_lexically_contained(path: &Path, directory: &Path) -> bool {
    if path.exists() {
        return path_is_contained(path, directory);
    }
    is_strict_subpath(&normalize_lexical(path), &normalize_lexical(directory))
}

fn normalize_lexical(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c.as_os_str()),
        }
    }
    out
}

fn canonical_json(val: &serde_json::Value) -> String {
    match val {
        serde_json::Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys
                .into_iter()
                .map(|k| {
                    format!(
                        "{}:{}",
                        serde_json::Value::String(k.clone()),
                        canonical_json(&map[k])
                    )
                })
                .collect();
            format!("{{{}}}", parts.join(","))
        }
        serde_json::Value::Array(arr) => {
            let parts: Vec<String> = arr.iter().map(canonical_json).collect();
            format!("[{}]", parts.join(","))
        }
        other => other.to_string(),
    }
}

fn load_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T> {
    let bytes = std::fs::read(path)?;
    serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))
        .map_err(|e| TekmorError::Io(format!("{}: {e}", path.display())))
}

fn load_optional_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<Option<T>> {
    let Some(bytes) = ok_if_found(std::fs::read(path))? else {
        return Ok(None);
    };
    serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))
        .map(Some)
        .map_err(|e| TekmorError::Io(format!("{}: {e}", path.display())))
}

fn index_generator(index: &IndexJson) -> Result<&str> {
    index
        .cmake
        .pointer("/generator/name")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| TekmorError::Io("missing cmake.generator.name".into()))
}

struct IndexedModel {
    name: String,
    model: IndexJson,
}

#[derive(Deserialize)]
struct ReferenceJson {
    #[serde(rename = "jsonFile")]
    json_file: String,
}

#[derive(Deserialize)]
struct IndexJson {
    cmake: serde_json::Value,
    reply: HashMap<String, ReferenceJson>,
}

#[derive(Deserialize)]
struct ConfigureInputsJson {
    version: serde_json::Value,
    inputs: Vec<ConfigureInputJson>,
    #[serde(rename = "globsDependent")]
    globs_dependent: Option<Vec<serde_json::Value>>,
}

#[derive(Deserialize)]
struct ConfigureInputJson {
    path: String,
    #[serde(rename = "isGenerated")]
    is_generated: Option<bool>,
}

#[derive(Deserialize)]
struct CodeModelTargetJson {
    name: String,
    #[serde(rename = "jsonFile")]
    json_file: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_presets_putting_debug_first_and_selects_targets() {
        let presets = vec![
            "Release".into(),
            "Debug".into(),
            "Config10".into(),
            "Config2".into(),
        ];
        assert_eq!(
            CMakeBuild::sorted_presets(&presets),
            vec!["Debug", "Config2", "Config10", "Release"]
        );

        let targets = vec!["app".into()];
        assert_eq!(
            CMakeBuild::select_target(None, &targets, false),
            Some("app".into())
        );
        assert_eq!(
            CMakeBuild::select_target(Some("old"), &targets, false),
            None
        );
        assert_eq!(
            CMakeBuild::select_target(Some("old"), &targets, true),
            Some("app".into())
        );
    }
}
