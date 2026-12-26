mod hardware;
mod monitor;
mod navigation;
mod tools;
mod workflow;
use hardware::{select_connection_from_inventory, uart_port};
pub mod commands;
mod dialogs;
pub mod output;
pub mod serial_session;
pub mod terminal_sessions;

use crate::preferences::{Page, PreferencesStore, ProjectPreferences, StoredProjectEntry};
use crate::theme::{self, AppearanceMode};
use gpui_kit::{Context, Window};
use ochetos_core::cmake_build::CMakeBuild;
use ochetos_core::command_runner::{CancelToken, ToolLog};
use ochetos_core::cube_bundles::{CubeBundle, CubeOnlineBundle, CubeToolStatus};
use ochetos_core::cube_cli::{
    ChipConnection, ChipInformation, CubeCLI, CubeProgrammer, OptionBytesInfo,
};
use ochetos_core::cube_installation::CubeInstallation;
use ochetos_core::error::{FlashProgress, OchetosError, Result};
use ochetos_core::firmware::FirmwareUsage;
use ochetos_core::hardware::{
    ChipReadStatus, ChipReadings, DFUDevice, DeviceDiscovery, DeviceMonitor, STLinkProbe,
    SerialDevice,
};
use ochetos_core::hardware_auto_selection::{
    HardwareAutoSelection, HardwareSelectionState, SelectionScope,
};
use ochetos_core::l10n::{self, AppLanguage};
use ochetos_core::project::FlashMethod;
use ochetos_core::serial_traffic::{SerialCommand, SerialSnippet};
use ochetos_core::stm32_workflow::{
    ConfirmedTarget, STM32Workflow, WorkflowAction, WorkflowContext, WorkflowEvent,
    WorkflowInteraction, WorkflowOutcome, WorkflowStage,
};
use ochetos_core::updater::{
    self, AppUpdaterState, DownloadProgress, InstallOutcome, ReleaseArtifact, UpdateAvailability,
    UpdateStatus,
};
use ochetos_workbench::console_buffer::LineKind;
use ochetos_workbench::console_buffer::{ConsoleBatch, ConsoleInbox, ConsoleMode};
use ochetos_workbench::layout::ConsolePane;
use output::{ConsoleKind, ConsoleTabState};
use serial_session::SerialMonitorSession;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use terminal_sessions::ProjectTerminalSessions;
use tokio::sync::mpsc;
use uuid::Uuid;

type BgCallback = Box<dyn FnOnce(&mut Workspace, &mut Context<'_, Workspace>) + Send>;

#[derive(Clone)]
struct WorkspaceEventTx(mpsc::UnboundedSender<BgCallback>);

impl WorkspaceEventTx {
    fn post(&self, f: impl FnOnce(&mut Workspace, &mut Context<'_, Workspace>) + Send + 'static) {
        // Device callbacks can run under driver locks. Never wait for the UI here.
        // The receiver closes when its owning workspace goes away.
        let _ = self.0.send(Box::new(f));
    }

    fn log_sink(
        &self,
        append: impl Fn(&mut Workspace, ConsoleBatch) + Send + Sync + 'static,
    ) -> ToolLog {
        let inbox = Arc::new(ConsoleInbox::new());
        let append = Arc::new(append);
        let tx = self.clone();
        Arc::new(move |chunk| {
            if inbox.append(chunk) {
                let inbox = inbox.clone();
                let append = append.clone();
                tx.post(move |ws, _| append(ws, inbox.drain(true)));
            }
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingSafetyAction {
    FlashFile { file: PathBuf, standalone: bool },
    EraseFlash,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingHardwareConfirmation {
    pub target: Target,
    pub action: PendingSafetyAction,
    pub connection: ChipConnection,
    pub chip: ChipInformation,
    pub require_bin_address: bool,
    pub address_input: String,
    pub error: Option<String>,
}

impl PendingHardwareConfirmation {
    pub fn parse_hex_address(input: &str) -> Option<u64> {
        ochetos_core::firmware_image::FirmwareImage::parse_load_address(input)
    }

    pub fn resolved_address(&self) -> Result<Option<u64>> {
        if !self.require_bin_address {
            return Ok(None);
        }
        Self::parse_hex_address(&self.address_input)
            .map(Some)
            .ok_or_else(|| OchetosError::msg(l10n::tr("core.image.missingBinaryAddress")))
    }
}

#[derive(Clone, Debug)]
pub struct PendingOptionBytes {
    pub chip: ChipInformation,
    pub info: OptionBytesInfo,
}

#[derive(Clone, Debug)]
pub enum PendingToolchainModal {
    GccMajorUpgrade {
        name: String,
        target_version: String,
        current_major: u64,
        new_major: u64,
    },
    RestoreBundle {
        previous: CubeBundle,
        current: CubeBundle,
    },
    RemoveObsolete {
        bundles: Vec<CubeBundle>,
    },
    UninstallBundle {
        name: String,
        versions: Vec<CubeBundle>,
    },
}

pub struct ActiveTask {
    pub id: Uuid,
    pub label: String,
    pub stage: Option<WorkflowStage>,
    pub cancel: CancelToken,
    pub blocks_quit: bool,
    pub uart_port: Option<String>,
    pub owner: Option<Target>,
    started_application: bool,
    last_flash_progress: Option<FlashProgress>,
}

impl ActiveTask {
    /// A write or erase must finish before the task can be stopped.
    pub const fn can_cancel(&self) -> bool {
        !matches!(
            self.stage,
            Some(WorkflowStage::Writing | WorkflowStage::Erasing)
        )
    }
}
/// Stable destination for device operations and console output, independent of navigation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Project(Uuid),
    Flash,
    Serial,
}
impl From<Uuid> for Target {
    fn from(id: Uuid) -> Self {
        Self::Project(id)
    }
}

/// A real project with a directory and its own device state.
pub struct ProjectState {
    pub entry: StoredProjectEntry,
    pub monitor: MonitorState,
    pub build: ConsoleTabState,
    pub state: TargetState,
    pub needs_discovery: bool,
    pub presets: Vec<String>,
    pub targets: Vec<String>,
    pub last_artifact: Option<PathBuf>,
    pub firmware_usage: Option<FirmwareUsage>,
}

/// Per-owner settings, output and interaction state.
pub struct TargetState {
    pub prefs: ProjectPreferences,
    pub corrupt_prefs_error: Option<String>,

    pub auto_selection: HardwareAutoSelection,
}

impl ProjectState {
    pub fn new(
        entry: StoredProjectEntry,
        prefs: ProjectPreferences,
        corrupt_prefs_error: Option<String>,
    ) -> Self {
        Self {
            entry,
            state: TargetState::new(prefs, corrupt_prefs_error),
            monitor: MonitorState::new(),
            build: ConsoleTabState::new(ConsoleMode::Build),
            needs_discovery: true,
            presets: Vec::new(),
            targets: Vec::new(),
            last_artifact: None,
            firmware_usage: None,
        }
    }
}
impl TargetState {
    fn new(prefs: ProjectPreferences, corrupt_prefs_error: Option<String>) -> Self {
        Self {
            prefs,
            corrupt_prefs_error,
            auto_selection: HardwareAutoSelection::new(),
        }
    }

    pub fn selection_state(&self) -> HardwareSelectionState {
        HardwareSelectionState {
            flash_method: self.prefs.configuration.flash,
            monitor_port: self.prefs.selected_monitor_port.clone(),
            flash_port: self.prefs.selected_flash_port.clone(),
            selected_probe_id: self.prefs.selected_probe_id,
            selected_dfu_id: self.prefs.selected_dfu_id,
        }
    }

    pub fn apply_selection_state(&mut self, state: HardwareSelectionState) {
        self.prefs.configuration.flash = state.flash_method;
        self.prefs.selected_monitor_port = state.monitor_port;
        self.prefs.selected_flash_port = state.flash_port;
        self.prefs.selected_probe_id = state.selected_probe_id;
        self.prefs.selected_dfu_id = state.selected_dfu_id;
    }
}

/// The connection and transcript belong to one monitor, independent of its view.
pub struct MonitorState {
    pub session: SerialMonitorSession,
    pub output: ConsoleTabState,
}
impl MonitorState {
    fn new() -> Self {
        Self {
            session: SerialMonitorSession::new(),
            output: ConsoleTabState::new(ConsoleMode::Serial),
        }
    }
}
/// Standalone programming has no `CMake` project or monitor.
pub struct FlashState {
    pub state: TargetState,
    pub file: Option<PathBuf>,
    pub output: ConsoleTabState,
}
/// The standalone monitor survives switching pages.
pub struct SerialState {
    pub state: TargetState,
    pub monitor: MonitorState,
}

/// Serializes status reads and writes without blocking unrelated workbench actions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CliTask {
    /// Read the current registration and skill link state.
    Refresh,
    /// Apply a user request and reload both rows.
    Change(ochetos_core::cli_support::CliAction),
}

/// Coordinates navigation, open projects and ongoing work on the `GPUI` thread.
pub struct Workspace {
    pub store: PreferencesStore,
    pub projects: Vec<ProjectState>,
    pub active_page: Page,
    pub flash: FlashState,
    pub serial: SerialState,
    pub tool_log: output::ConsoleTabState,
    pub serial_devices: Vec<SerialDevice>,
    pub probes: Vec<STLinkProbe>,
    pub dfu_devices: Vec<DFUDevice>,
    pub chip_readings: ChipReadings,
    pub reading_chips: HashSet<u64>,
    pub cube_install: CubeInstallation,
    pub cube_cli: Option<CubeCLI>,
    pub tool_status: Option<CubeToolStatus>,
    pub online_bundles: HashMap<String, CubeOnlineBundle>,
    pub cli_status: Option<Result<ochetos_core::cli_support::CliInstallStatus>>,
    pub cli_task: Option<CliTask>,
    pub skill_status: Option<Result<ochetos_core::cli_support::SkillInstallStatus>>,
    pub updater: AppUpdaterState,
    pub active_task: Option<ActiveTask>,
    pub terminal_sessions: ProjectTerminalSessions,
    pub pending_confirmation: Option<PendingHardwareConfirmation>,
    pub pending_option_bytes: Option<PendingOptionBytes>,
    pub pending_toolchain_modal: Option<PendingToolchainModal>,
    pub status_notice: Option<(theme::CalloutKind, String)>,
    pub notice_seq: u64,
    pub tool_op_seq: u64,
    pub search_history: ochetos_workbench::SearchHistory,
    event_tx: WorkspaceEventTx,
    _device_monitor: Option<DeviceMonitor>,
    _event_task: gpui_kit::Task<()>,
}

impl Workspace {
    pub fn initialize(store: PreferencesStore, cx: &mut Context<'_, Self>) -> Self {
        l10n::set_language(store.data().language);
        let cube_install = CubeInstallation::new(CubeInstallation::default_directory());
        let cube_cli = None;
        let decode_prefs = |id| {
            store
                .project_prefs(id)
                .map_or_else(|e| (ProjectPreferences::default(), Some(e)), |p| (p, None))
        };

        let mut projects = Vec::new();
        for entry in &store.data().projects {
            let (prefs, err) = decode_prefs(entry.id);
            let mut p = ProjectState::new(entry.clone(), prefs, err);
            p.state
                .auto_selection
                .reset_overrides(Some(p.state.prefs.configuration.flash));
            projects.push(p);
        }

        let active_page = store
            .data()
            .last_page
            .clone()
            .filter(|sec| match sec {
                Page::Project(id) => projects.iter().any(|p| p.entry.id == *id),
                _ => true,
            })
            .or_else(|| store.data().projects.first().map(|p| Page::Project(p.id)))
            .unwrap_or(Page::Devices);

        let (tx, mut rx) = mpsc::unbounded_channel::<BgCallback>();
        let event_tx = WorkspaceEventTx(tx);
        let event_task = cx.spawn(async move |this, cx| {
            const LIMIT: usize = 64;
            let mut batch = Vec::with_capacity(LIMIT);
            while rx.recv_many(&mut batch, LIMIT).await != 0 {
                if this
                    .update(cx, |ws, cx| {
                        #[expect(
                            clippy::iter_with_drain,
                            reason = "reuse the receive buffer across batches"
                        )]
                        batch.drain(..).for_each(|ev| ev(ws, cx));
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
                if !rx.is_empty() {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(1))
                        .await;
                }
            }
        });
        let hw_tx = event_tx.clone();
        let monitor = DeviceMonitor::new(move || hw_tx.post(|w, _| w.refresh_hardware()));

        let mut ws = Self {
            flash: FlashState {
                file: None,
                output: ConsoleTabState::new(ConsoleMode::Build),
                state: TargetState::new(store.data().flash_preferences.clone(), None),
            },
            serial: SerialState {
                monitor: MonitorState::new(),
                state: TargetState::new(store.data().serial_preferences.clone(), None),
            },
            store,
            projects,
            active_page,

            tool_log: output::ConsoleTabState::new(
                ochetos_workbench::console_buffer::ConsoleMode::Build,
            ),
            serial_devices: Vec::new(),
            probes: Vec::new(),
            dfu_devices: Vec::new(),
            chip_readings: ChipReadings::new(),
            reading_chips: HashSet::new(),
            cube_install,
            cube_cli,
            tool_status: None,
            online_bundles: HashMap::new(),
            cli_status: None,
            cli_task: None,
            skill_status: None,
            updater: AppUpdaterState::new(
                env!("CARGO_PKG_VERSION"),
                option_env!("OCHETOS_UPDATE_MANIFEST_URL").map(str::to_string),
                option_env!("OCHETOS_UPDATE_PUBLIC_KEY").map(str::to_string),
            ),
            active_task: None,
            terminal_sessions: ProjectTerminalSessions::default(),
            pending_confirmation: None,
            pending_option_bytes: None,
            pending_toolchain_modal: None,
            status_notice: None,
            notice_seq: 0,
            tool_op_seq: 0,
            search_history: ochetos_workbench::SearchHistory::default(),
            event_tx,
            _device_monitor: Some(monitor),
            _event_task: event_task,
        };

        if let Page::Project(id) = ws.active_page {
            ws.load_project(id, cx);
        }
        ws.refresh_hardware();
        // Test windows use synthetic projects and must never invoke a host toolchain.
        #[cfg(not(test))]
        {
            ws.refresh_tool_status(cx);
            ws.run_cli_task(CliTask::Refresh, cx);
        }

        if ws.store.data().auto_check_updates && ws.updater.can_check() {
            ws.check_for_updates(cx);
        }

        ws
    }

    pub(super) fn spawn_thread<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
        finish: impl FnOnce(&mut Self, T, &mut Context<'_, Self>) + Send + 'static,
    ) {
        let tx = self.event_tx.clone();
        std::thread::spawn(move || {
            let res = work();
            tx.post(move |w, cx| finish(w, res, cx));
        });
    }

    fn start_task(
        &mut self,
        label: String,
        stage: Option<WorkflowStage>,
        blocks_quit: bool,
    ) -> (Uuid, CancelToken) {
        let id = Uuid::new_v4();
        let cancel = CancelToken::new();
        self.active_task = Some(ActiveTask {
            id,
            label,
            stage,
            cancel: cancel.clone(),
            blocks_quit,
            uart_port: None,
            owner: None,
            started_application: false,
            last_flash_progress: None,
        });
        (id, cancel)
    }

    pub fn project(&self, id: Uuid) -> Option<&ProjectState> {
        self.projects.iter().find(|p| p.entry.id == id)
    }

    pub fn project_mut(&mut self, id: Uuid) -> Option<&mut ProjectState> {
        self.projects.iter_mut().find(|p| p.entry.id == id)
    }

    /// Resolve the owner captured by the initiating control.
    pub fn target(&self, id: impl Into<Target>) -> Option<&TargetState> {
        match id.into() {
            Target::Project(id) => self.project(id).map(|p| &p.state),
            Target::Serial => Some(&self.serial.state),
            Target::Flash => Some(&self.flash.state),
        }
    }
    pub fn target_mut(&mut self, id: impl Into<Target>) -> Option<&mut TargetState> {
        match id.into() {
            Target::Project(id) => self.project_mut(id).map(|p| &mut p.state),
            Target::Serial => Some(&mut self.serial.state),
            Target::Flash => Some(&mut self.flash.state),
        }
    }

    /// Resolve only consoles the requested owner actually provides.
    pub fn console_tab(
        &self,
        kind: ConsoleKind,
        owner: Option<Target>,
    ) -> Option<&ConsoleTabState> {
        match kind {
            ConsoleKind::ToolLog => Some(&self.tool_log),
            ConsoleKind::Serial => Some(&self.monitor(owner?)?.output),
            ConsoleKind::Build => match owner? {
                Target::Project(id) => Some(&self.project(id)?.build),
                Target::Flash => Some(&self.flash.output),
                Target::Serial => None,
            },
        }
    }
    pub fn console_tab_mut(
        &mut self,
        kind: ConsoleKind,
        owner: Option<Target>,
    ) -> Option<&mut ConsoleTabState> {
        match kind {
            ConsoleKind::ToolLog => Some(&mut self.tool_log),
            ConsoleKind::Serial => Some(&mut self.monitor_mut(owner?)?.output),
            ConsoleKind::Build => match owner? {
                Target::Project(id) => Some(&mut self.project_mut(id)?.build),
                Target::Flash => Some(&mut self.flash.output),
                Target::Serial => None,
            },
        }
    }
    pub fn update_target_prefs(
        &mut self,
        id: impl Into<Target>,
        cx: &mut Context<'_, Self>,
        f: impl FnOnce(&mut TargetState),
    ) {
        let id = id.into();
        if let Some(p) = self.target_mut(id) {
            let format = p.prefs.receive_format;
            let previous = p.prefs.configuration.cmake.clone();
            f(p);
            let reset_decoder = format != p.prefs.receive_format;
            let next = &p.prefs.configuration.cmake;
            if previous != *next
                && let Target::Project(pid) = id
            {
                let reset_targets = previous.configure_preset != next.configure_preset
                    || previous.build_type != next.build_type;
                if let Some(project) = self.project_mut(pid) {
                    project.last_artifact = None;
                    project.firmware_usage = None;
                    if reset_targets {
                        project.targets.clear();
                    }
                }
            }
            if reset_decoder && let Some(m) = self.monitor_mut(id) {
                m.finish_stream();
            }
            self.persist_target_prefs(id);
            cx.notify();
        }
    }

    pub fn save_preferences(&mut self) {
        if let Err(err) = self.store.save() {
            self.set_banner(
                theme::CalloutKind::Danger,
                l10n::tr_args("error.configSave", &[&err.to_string()]),
            );
        }
    }

    fn load_project(&mut self, id: Uuid, cx: &mut Context<'_, Self>) {
        let Some(p) = self.project_mut(id) else {
            return;
        };
        if let Some(err) = p.state.corrupt_prefs_error.clone() {
            self.report_error(err, cx);
            return;
        }
        if !p.needs_discovery {
            return;
        }
        match CMakeBuild::project_presets(&p.entry.path) {
            Ok(names) => {
                let (names, selected) =
                    CMakeBuild::select_preset(&names, &p.state.prefs.configuration.cmake, true);
                p.presets = names;
                p.state.prefs.configuration.cmake.configure_preset = selected;
                self.persist_target_prefs(id);
                self.discover_if_ready(cx);
            }
            Err(err) => self.report_error(err, cx),
        }
    }

    fn discover_if_ready(&mut self, cx: &mut Context<'_, Self>) {
        if let Page::Project(id) = self.active_page
            && !self.busy()
            && self
                .tool_status
                .as_ref()
                .is_some_and(|s| s.build_issue.is_none())
            && let Some(p) = self.projects.iter_mut().find(|p| p.entry.id == id)
            && p.state.corrupt_prefs_error.is_none()
            && p.needs_discovery
            && p.entry.path.join("CMakeLists.txt").is_file()
        {
            p.needs_discovery = false;
            self.run_workflow(id, WorkflowAction::Inspect, None, None, cx);
        }
    }

    fn validated_folder(path: &Path) -> Result<PathBuf> {
        let canonical = dunce::canonicalize(path)?;
        CMakeBuild::project_presets(&canonical)?;
        Ok(canonical)
    }

    #[expect(
        clippy::needless_pass_by_value,
        reason = "passed as fn pointer to Workspace::choose_path"
    )]
    pub fn add_project(&mut self, path: PathBuf, cx: &mut Context<'_, Self>) {
        let canonical = match Self::validated_folder(&path) {
            Ok(p) => p,
            Err(e) => return self.report_error(e, cx),
        };
        if let Some(existing) = self.projects.iter().find(|p| p.entry.path == canonical) {
            self.navigate(Page::Project(existing.entry.id), cx);
            return;
        }
        let id = Uuid::new_v4();
        let name = canonical
            .file_name()
            .unwrap_or(canonical.as_os_str())
            .to_string_lossy()
            .into_owned();
        let entry = StoredProjectEntry {
            id,
            name,
            path: canonical,
        };
        self.store.data_mut().projects.push(entry.clone());
        self.projects.push(ProjectState::new(
            entry,
            ProjectPreferences::default(),
            None,
        ));
        self.refresh_hardware();
        self.navigate(Page::Project(id), cx);
    }

    pub fn relocate_project(&mut self, id: Uuid, new_path: &Path, cx: &mut Context<'_, Self>) {
        if self.busy() {
            return;
        }
        let canonical = match Self::validated_folder(new_path) {
            Ok(p) => p,
            Err(e) => return self.report_error(e, cx),
        };
        if self
            .projects
            .iter()
            .any(|p| p.entry.id != id && p.entry.path == canonical)
        {
            return self.report_error(l10n::tr("error.duplicateProject"), cx);
        }
        if !self.store.relocate_project(id, canonical) {
            return;
        }
        self.terminal_sessions.close_project(id);
        let Some(entry) = self
            .store
            .data()
            .projects
            .iter()
            .find(|e| e.id == id)
            .cloned()
        else {
            return;
        };
        if let Some(p) = self.project_mut(id) {
            p.monitor.session.disconnect();
            *p = ProjectState::new(
                entry,
                p.state.prefs.clone(),
                p.state.corrupt_prefs_error.clone(),
            );
            p.state
                .auto_selection
                .reset_overrides(Some(p.state.prefs.configuration.flash));
        }
        self.navigate(Page::Project(id), cx);
    }

    pub fn clean_project_cache(&mut self, id: Uuid, cx: &mut Context<'_, Self>) {
        if self.busy() {
            return;
        }
        let Some(p) = self.project_mut(id) else {
            return;
        };
        let path = p.entry.path.clone();
        // A cancelled or failed clean can already have removed the last ELF.
        p.last_artifact = None;
        p.firmware_usage = None;
        let (task_id, cancel) = self.start_task(l10n::tr("action.cleanProjectCache"), None, false);
        self.spawn_thread(
            move || CMakeBuild::default().clean_cache(&path, &cancel),
            move |w, result, cx| {
                if w.active_task.as_ref().is_none_or(|t| t.id != task_id) {
                    return;
                }
                w.active_task = None;
                match result {
                    Ok(()) => w.set_banner(
                        theme::CalloutKind::Success,
                        l10n::tr("notice.clearedBuildCache"),
                    ),
                    Err(OchetosError::Cancelled) => {
                        w.set_banner(theme::CalloutKind::Neutral, l10n::tr("status.cancelled"));
                    }
                    Err(e) => w.report_error(e, cx),
                }
                w.discover_if_ready(cx);
            },
        );
        cx.notify();
    }

    pub fn clean_all_build_caches(&mut self, cx: &mut Context<'_, Self>) {
        if self.busy() {
            return;
        }
        for project in &mut self.projects {
            project.last_artifact = None;
            project.firmware_usage = None;
        }
        let (task_id, cancel) = self.start_task(l10n::tr("settings.buildCache.title"), None, false);
        self.spawn_thread(
            move || CMakeBuild::default().clean_all_caches(&cancel),
            move |w, result, cx| {
                if w.active_task.as_ref().is_none_or(|t| t.id != task_id) {
                    return;
                }
                w.active_task = None;
                match result {
                    Ok(0) => {
                        w.set_banner(theme::CalloutKind::Neutral, l10n::tr("notice.noBuildCache"));
                    }
                    Ok(_) => w.set_banner(
                        theme::CalloutKind::Success,
                        l10n::tr("notice.clearedBuildCache"),
                    ),
                    Err(OchetosError::Cancelled) => {
                        w.set_banner(theme::CalloutKind::Neutral, l10n::tr("status.cancelled"));
                    }
                    Err(err) => w.report_error(err, cx),
                }
                w.discover_if_ready(cx);
            },
        );
        cx.notify();
    }

    pub fn remove_project(&mut self, id: Uuid, cx: &mut Context<'_, Self>) {
        if self.busy() {
            return;
        }
        if let Some(proj) = self.project_mut(id) {
            proj.monitor.session.disconnect();
        }
        self.terminal_sessions.close_project(id);
        self.projects.retain(|p| p.entry.id != id);
        self.store.remove_project(id);
        if self.active_page == Page::Project(id) {
            self.navigate(self.default_page(), cx);
        } else {
            self.save_preferences();
            cx.notify();
        }
    }

    pub fn persist_target_prefs(&mut self, id: impl Into<Target>) {
        match id.into() {
            Target::Flash => {
                self.store.data_mut().flash_preferences = self.flash.state.prefs.clone();
            }
            Target::Serial => {
                self.store.data_mut().serial_preferences = self.serial.state.prefs.clone();
            }
            Target::Project(id) => {
                let Some(proj) = self
                    .projects
                    .iter()
                    .find(|p| p.entry.id == id)
                    .map(|p| &p.state)
                else {
                    return;
                };
                if let Some(err) = &proj.corrupt_prefs_error {
                    self.set_banner(theme::CalloutKind::Danger, err.clone());
                    return;
                }
                if let Err(err) = self.store.set_project_prefs(id, &proj.prefs) {
                    self.set_banner(theme::CalloutKind::Danger, err.to_string());
                    return;
                }
            }
        }
        self.save_preferences();
    }
    pub fn busy(&self) -> bool {
        self.active_task.is_some()
            || matches!(self.updater.status, UpdateStatus::Installing)
            || self.pending_confirmation.is_some()
            || self.pending_toolchain_modal.is_some()
            || self.pending_option_bytes.is_some()
            || !self.reading_chips.is_empty()
    }

    pub fn choose_toolchain(&mut self, id: Uuid, path: PathBuf, cx: &mut Context<'_, Self>) {
        if self.busy() {
            return;
        }
        let Some(p) = self.project_mut(id) else {
            return;
        };
        let file = match dunce::canonicalize(path) {
            Ok(file) => file,
            Err(e) => return self.report_error(e, cx),
        };
        let Some(rel) = file
            .strip_prefix(&p.entry.path)
            .ok()
            .and_then(Path::to_str)
            .filter(|_| {
                file.is_file()
                    && file
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("cmake"))
            })
        else {
            return self.report_error(l10n::tr("core.project.invalidToolchainPath"), cx);
        };
        let mut config = p.state.prefs.configuration.clone();
        config.cmake.toolchain_file = Some(rel.to_string());
        config.cmake.configure_preset = None;
        config.cmake.target = None;
        if let Err(e) = config.validate() {
            return self.report_error(e, cx);
        }
        p.state.prefs.configuration = config;
        p.targets.clear();
        p.last_artifact = None;
        p.needs_discovery = true;
        self.persist_target_prefs(id);
        self.discover_if_ready(cx);
        cx.notify();
    }

    pub fn set_appearance(
        &mut self,
        mode: AppearanceMode,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let scale = self.store.data().text_scale;
        self.store.data_mut().appearance = mode;
        self.save_preferences();
        theme::apply_theme(mode, scale, Some(window), cx);
        cx.notify();
    }

    pub fn set_text_scale(&mut self, scale: f32, window: &mut Window, cx: &mut Context<'_, Self>) {
        let clamped = scale.clamp(0.85, 1.35);
        let mode = self.store.data().appearance;
        self.store.data_mut().text_scale = clamped;
        self.save_preferences();
        theme::apply_theme(mode, clamped, Some(window), cx);
        cx.notify();
    }

    pub fn set_language(&mut self, lang: AppLanguage, cx: &mut Context<'_, Self>) {
        self.store.data_mut().language = lang;
        l10n::set_language(lang);
        theme::sync_component_locale(lang);
        commands::register_menus(cx);
        self.save_preferences();
        cx.notify();
    }

    pub fn stop_active_task(&mut self, cx: &mut Context<'_, Self>) {
        if let Some(ref task) = self.active_task
            && task.can_cancel()
        {
            task.cancel.cancel();
            cx.notify();
        }
    }

    pub(super) fn disconnect_for_quit(&mut self, cx: &mut Context<'_, Self>) {
        self.stop_active_task(cx);
        for proj in &mut self.projects {
            proj.monitor.session.disconnect();
        }
        self.serial.monitor.session.disconnect();
        self.terminal_sessions.stop_all_bounded();
    }

    pub fn prepare_for_quit(&mut self, cx: &mut Context<'_, Self>) -> bool {
        if matches!(self.cli_task, Some(CliTask::Change(_))) {
            self.report_error(l10n::tr("settings.cli.busy"), cx);
            return false;
        }
        if matches!(self.updater.status, UpdateStatus::Installing)
            && !self.updater.is_installer_handoff()
        {
            self.report_error(l10n::tr("settings.updates.installing"), cx);
            return false;
        }
        if let Some(task) = self.active_task.as_ref().filter(|t| t.blocks_quit) {
            let message = if task.stage.is_some() {
                l10n::tr("error.cannotQuitWhileWriting")
            } else {
                l10n::tr("error.waitForToolchain")
            };
            self.report_error(message, cx);
            return false;
        }
        self.disconnect_for_quit(cx);
        true
    }

    /// Resolve the source file on demand so scrolling diagnostics never blocks on disk.
    pub fn reveal_diagnostic(&self, path: PathBuf) {
        self.spawn_thread(
            move || {
                let file = dunce::canonicalize(&path)
                    .and_then(|file| file.metadata().map(|m| (file, m.is_file())));
                (path, file)
            },
            |w, (path, file), cx| match file {
                Ok((file, true)) => cx.reveal_path(&file),
                Ok((_, false)) => w.report_error(
                    l10n::tr_args("error.sourceNotFile", &[&path.display().to_string()]),
                    cx,
                ),
                Err(err) => w.report_error(
                    l10n::tr_args(
                        "error.sourceAccess",
                        &[&path.display().to_string(), &err.to_string()],
                    ),
                    cx,
                ),
            },
        );
    }

    pub fn set_banner(&mut self, kind: theme::CalloutKind, msg: String) {
        self.status_notice = Some((kind, msg));
        self.notice_seq = self.notice_seq.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ochetos_core::cube_cli::OptionByteEntry;

    #[test]
    fn bin_load_address_validation_enforces_32bit_hex_bounds() {
        for invalid in ["", "0x", "0x+1", "0x1_00", "0x１２", "0x000000000"] {
            assert_eq!(
                PendingHardwareConfirmation::parse_hex_address(invalid),
                None
            );
        }
        assert_eq!(
            PendingHardwareConfirmation::parse_hex_address("0x08000000"),
            Some(0x0800_0000)
        );
        assert_eq!(
            PendingHardwareConfirmation::parse_hex_address("0X08010000"),
            Some(0x0801_0000)
        );
        assert_eq!(
            PendingHardwareConfirmation::parse_hex_address("08000000"),
            None
        );
        assert_eq!(
            PendingHardwareConfirmation::parse_hex_address("0x100000000"),
            None
        );
        assert_eq!(
            PendingHardwareConfirmation::parse_hex_address("not_hex"),
            None
        );
    }

    #[test]
    fn connection_selection_prefers_dfu_swd_and_usb_uart_deterministically() {
        let probe = STLinkProbe {
            id: 7,
            label: "ST-LINK V3".into(),
            serial_number: Some("ABC".into()),
        };
        let dfu = DFUDevice {
            id: 9,
            label: "STM32 BOOTLOADER".into(),
            serial_number: Some("DFU1".into()),
        };
        let uart = SerialDevice {
            id: "COM7".into(),
            label: "COM7".into(),
            registry_id: 3,
            is_usb: true,
            product_name: Some("CP2102".into()),
            usb_identity: None,
        };
        let sel = HardwareSelectionState {
            flash_method: FlashMethod::Dfu,
            monitor_port: Some("COM7".into()),
            flash_port: Some("COM7".into()),
            selected_probe_id: Some(7),
            selected_dfu_id: Some(9),
        };
        let duplicate = STLinkProbe {
            id: 11,
            ..probe.clone()
        };
        assert!(
            select_connection_from_inventory(
                FlashMethod::Swd,
                &sel,
                &[],
                &[probe.clone(), duplicate.clone()],
                &[]
            )
            .is_err()
        );
        assert!(
            select_connection_from_inventory(FlashMethod::Swd, &sel, &[], &[duplicate], &[])
                .is_err()
        );
        assert!(
            select_connection_from_inventory(
                FlashMethod::Dfu,
                &sel,
                &[],
                &[],
                &[DFUDevice {
                    id: 22,
                    ..dfu.clone()
                }]
            )
            .is_err()
        );
        assert!(
            select_connection_from_inventory(
                FlashMethod::Uart,
                &sel,
                &[SerialDevice {
                    id: "COM8".into(),
                    ..uart.clone()
                }],
                &[],
                &[]
            )
            .is_err()
        );
        let (dfu_conn, count) = select_connection_from_inventory(
            FlashMethod::Dfu,
            &sel,
            std::slice::from_ref(&uart),
            std::slice::from_ref(&probe),
            std::slice::from_ref(&dfu),
        )
        .unwrap();
        assert_eq!(count, 1);
        assert_eq!(dfu_conn, ChipConnection::Dfu(dfu));

        let (swd_conn, _) = select_connection_from_inventory(
            FlashMethod::Swd,
            &sel,
            std::slice::from_ref(&uart),
            std::slice::from_ref(&probe),
            &[],
        )
        .unwrap();
        assert_eq!(swd_conn, ChipConnection::Swd(probe));

        let (uart_conn, _) = select_connection_from_inventory(
            FlashMethod::Uart,
            &sel,
            std::slice::from_ref(&uart),
            &[],
            &[],
        )
        .unwrap();
        assert_eq!(uart_conn, ChipConnection::Uart(uart));
    }

    #[test]
    fn option_bytes_rdp_protection_and_firmware_usage_summary_format_cleanly() {
        let protected = OptionBytesInfo {
            rdp_value: Some("0xCC".into()),
            rdp_level: ochetos_core::cube_cli::RdpLevel::Level2,
            raw_output: "RDP : 0xCC (Level 2)".into(),
            entries: vec![OptionByteEntry {
                name: "RDP".into(),
                value: "0xCC".into(),
                description: Some("Level 2".into()),
            }],
        };
        assert!(protected.is_read_protected());

        let usage = FirmwareUsage {
            flash_bytes: 32 * 1024,
            flash_capacity: 128 * 1024,
        };
        assert_eq!(usage.flash_bytes, 32 * 1024);
        assert!((usage.utilization() - 0.25).abs() < 0.001);
    }

    #[gpui_kit::test]
    fn standalone_pages_isolate_active_console_and_preserve_project_layout(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::AppContext as _;
        use ochetos_workbench::console_buffer::LineKind;

        let _guard = crate::lock_workspace_test();
        let root = std::env::temp_dir().join(format!("ochetos-ws-layout-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let _cleanup =
            std::mem::DropGuard::new(root.clone(), |dir| std::fs::remove_dir_all(dir).unwrap());
        let mut store = PreferencesStore::load_or_default(root.join("settings.json")).unwrap();
        store.data_mut().auto_check_updates = false;
        let ws = cx.new(|cx| Workspace::initialize(store, cx));

        ws.update(cx, |w, cx| {
            let project_id = Uuid::new_v4();
            let mut project = ProjectState::new(
                StoredProjectEntry {
                    id: project_id,
                    name: "Blink".into(),
                    path: root,
                },
                ProjectPreferences::default(),
                None,
            );
            project.needs_discovery = false;
            w.projects.push(project);
            w.navigate(Page::Project(project_id), cx);
            w.toggle_workbench_split(cx);
            w.show_pane(ConsolePane::BuildLog, cx);
            let saved_layout = w.store.data().workbench_layout.clone();

            w.flash.output.append_direct("flash marker", LineKind::Info);
            w.serial
                .monitor
                .output
                .append_direct("serial marker", LineKind::Info);
            w.tool_log.append_direct("tools marker", LineKind::Info);

            for page in [Page::Settings, Page::Flash, Page::Serial, Page::Toolchains] {
                w.navigate(page.clone(), cx);
                if let Some(tab) = w.active_tab_mut() {
                    tab.clear();
                }
                assert_eq!(
                    w.flash.output.buffer.transcript().contains("flash marker"),
                    page == Page::Settings
                );
                assert_eq!(
                    w.serial
                        .monitor
                        .output
                        .buffer
                        .transcript()
                        .contains("serial marker"),
                    matches!(page, Page::Settings | Page::Flash)
                );
                assert_eq!(
                    w.tool_log.buffer.transcript().contains("tools marker"),
                    page != Page::Toolchains
                );
            }

            w.navigate(Page::Serial, cx);
            assert_eq!(w.active_pane(), ConsolePane::Serial);
            w.toggle_workbench_split(cx);
            w.active_tab_mut().unwrap().find_open = true;
            assert!(
                w.console_tab(ConsoleKind::Serial, Some(Target::Serial))
                    .unwrap()
                    .find_open
            );
            assert!(
                !w.console_tab(ConsoleKind::Serial, Some(project_id.into()))
                    .unwrap()
                    .find_open
            );

            w.navigate(Page::Flash, cx);
            assert_eq!(w.active_pane(), ConsolePane::BuildLog);
            assert!(!w.active_tab_mut().unwrap().find_open);

            w.navigate(Page::Project(project_id), cx);
            assert_eq!(w.store.data().workbench_layout, saved_layout);
        });
    }
}
