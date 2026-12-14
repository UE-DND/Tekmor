pub mod commands;
mod dialogs;
pub mod output;
pub mod serial_session;
pub mod terminal_sessions;

use crate::preferences::{
    PreferencesStore, ProjectPreferences, SidebarSection, StoredProjectEntry,
};
use crate::theme::{self, AppearanceMode};
use gpui_kit::{Context, Window};
use output::{ConsoleKind, WorkspaceOutput};
use serial_session::SerialMonitorSession;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Poll, Waker};
use tekmor_core::cmake_build::CMakeBuild;
use tekmor_core::command_runner::{CancelToken, ToolLog};
use tekmor_core::cube_bundles::{CubeBundle, CubeOnlineBundle, CubeToolStatus};
use tekmor_core::cube_cli::{
    ChipConnection, ChipInformation, CubeCLI, CubeProgrammer, OptionBytesInfo,
};
use tekmor_core::cube_installation::CubeInstallation;
use tekmor_core::error::{FlashProgress, Result, TekmorError};
use tekmor_core::firmware::FirmwareUsage;
use tekmor_core::hardware::{
    ChipReadStatus, ChipReadings, DFUDevice, DeviceDiscovery, DeviceMonitor, STLinkProbe,
    SerialDevice,
};
use tekmor_core::hardware_auto_selection::{
    HardwareAutoSelection, HardwareSelectionState, SelectionScope,
};
use tekmor_core::l10n::{self, AppLanguage};
use tekmor_core::project::FlashMethod;
use tekmor_core::serial_traffic::{SerialCommand, SerialSnippet};
use tekmor_core::stm32_workflow::{
    ConfirmedTarget, STM32Workflow, WorkflowAction, WorkflowContext, WorkflowEvent,
    WorkflowInteraction, WorkflowOutcome, WorkflowStage,
};
use tekmor_core::updater::{
    self, AppUpdaterState, ReleaseArtifact, UpdateAvailability, UpdateStatus,
};
use tekmor_workbench::console_buffer::LineKind;
use tekmor_workbench::layout::ConsolePane;
use terminal_sessions::ProjectTerminalSessions;
use uuid::Uuid;

// Async std-only single-consumer queue so background threads wake GPUI with zero polling.
struct AsyncQueueInner<T> {
    items: VecDeque<T>,
    waker: Option<Waker>,
    closed: bool,
}

pub struct WorkspaceEventTx<T>(Arc<Mutex<AsyncQueueInner<T>>>);

impl<T> Clone for WorkspaceEventTx<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

pub struct WorkspaceEventRx<T>(Arc<Mutex<AsyncQueueInner<T>>>);

pub fn workspace_channel<T>() -> (WorkspaceEventTx<T>, WorkspaceEventRx<T>) {
    let inner = Arc::new(Mutex::new(AsyncQueueInner {
        items: VecDeque::new(),
        waker: None,
        closed: false,
    }));
    (WorkspaceEventTx(inner.clone()), WorkspaceEventRx(inner))
}

impl<T> WorkspaceEventTx<T> {
    pub fn send(&self, item: T) {
        let mut guard = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if guard.closed {
            return;
        }
        guard.items.push_back(item);
        if let Some(waker) = guard.waker.take() {
            waker.wake();
        }
    }
}

impl<T> Drop for WorkspaceEventRx<T> {
    fn drop(&mut self) {
        let mut guard = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        guard.closed = true;
        guard.waker = None;
        guard.items.clear();
    }
}

impl<T> WorkspaceEventRx<T> {
    pub async fn recv_batch(&self) -> Option<Vec<T>> {
        std::future::poll_fn(|cx| {
            let mut guard = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            if !guard.items.is_empty() {
                Poll::Ready(Some(guard.items.drain(..).collect()))
            } else if guard.closed {
                Poll::Ready(None)
            } else {
                guard.waker = Some(cx.waker().clone());
                Poll::Pending
            }
        })
        .await
    }
}

type BgCallback = Box<dyn FnOnce(&mut Workspace, &mut Context<'_, Workspace>) + Send>;

impl WorkspaceEventTx<BgCallback> {
    fn post(&self, f: impl FnOnce(&mut Workspace, &mut Context<'_, Workspace>) + Send + 'static) {
        self.send(Box::new(f));
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingSafetyAction {
    FlashFile { file: PathBuf, standalone: bool },
    EraseFlash,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingHardwareConfirmation {
    pub project_id: Uuid,
    pub action: PendingSafetyAction,
    pub connection: ChipConnection,
    pub chip: ChipInformation,
    pub require_bin_address: bool,
    pub address_input: String,
    pub error: Option<String>,
}

impl PendingHardwareConfirmation {
    pub fn parse_hex_address(input: &str) -> Option<u64> {
        let trimmed = input.trim();
        let hex_digits = trimmed
            .strip_prefix("0x")
            .or_else(|| trimmed.strip_prefix("0X"))?;
        if hex_digits.is_empty()
            || hex_digits.len() > 8
            || !hex_digits.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return None;
        }
        u32::from_str_radix(hex_digits, 16).ok().map(u64::from)
    }

    pub fn resolved_address(&self) -> Result<Option<u64>> {
        if !self.require_bin_address {
            return Ok(None);
        }
        Self::parse_hex_address(&self.address_input)
            .map(Some)
            .ok_or_else(|| TekmorError::msg(l10n::tr("core.image.missingBinaryAddress")))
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
}

pub struct ActiveTask {
    pub id: Uuid,
    pub label: String,
    pub stage: Option<WorkflowStage>,
    pub cancel: CancelToken,
    pub blocks_quit: bool,
}

pub struct ProjectState {
    pub entry: StoredProjectEntry,
    pub prefs: ProjectPreferences,
    pub corrupt_prefs_error: Option<String>,
    pub needs_discovery: bool,
    pub presets: Vec<String>,
    pub targets: Vec<String>,
    pub last_artifact: Option<PathBuf>,
    pub firmware_usage: Option<FirmwareUsage>,
    pub started_application: bool,
    pub last_flash_progress: Option<FlashProgress>,
    pub output: WorkspaceOutput,
    pub serial: SerialMonitorSession,
    pub auto_selection: HardwareAutoSelection,
}

impl ProjectState {
    pub fn new(
        entry: StoredProjectEntry,
        prefs: ProjectPreferences,
        corrupt_prefs_error: Option<String>,
    ) -> Self {
        let needs_discovery = !entry.id.is_nil();
        Self {
            entry,
            prefs,
            corrupt_prefs_error,
            needs_discovery,
            presets: Vec::new(),
            targets: Vec::new(),
            last_artifact: None,
            firmware_usage: None,
            started_application: false,
            last_flash_progress: None,
            output: WorkspaceOutput::new(),
            serial: SerialMonitorSession::new(),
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

pub struct Workspace {
    pub store: PreferencesStore,
    pub projects: Vec<ProjectState>,
    pub active_section: SidebarSection,
    pub device_flash: bool,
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
    pub updater: AppUpdaterState,
    pub active_task: Option<ActiveTask>,
    pub terminal_sessions: ProjectTerminalSessions,
    pub pending_confirmation: Option<PendingHardwareConfirmation>,
    pub pending_option_bytes: Option<PendingOptionBytes>,
    pub pending_toolchain_modal: Option<PendingToolchainModal>,
    pub status_notice: Option<(theme::CalloutKind, String)>,
    pub notice_seq: u64,
    event_tx: WorkspaceEventTx<BgCallback>,
    _device_monitor: Option<DeviceMonitor>,
    event_task: Option<gpui_kit::Task<()>>,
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
            p.auto_selection
                .reset_overrides(Some(p.prefs.configuration.flash));
            projects.push(p);
        }

        // The standalone workbench has preferences and a serial session but no
        // CMake directory and never appears among persisted project folders.
        let standalone = Uuid::nil();
        let (prefs, err) = decode_prefs(standalone);
        projects.push(ProjectState::new(
            StoredProjectEntry {
                id: standalone,
                name: l10n::tr("pane.serial"),
                path: PathBuf::new(),
            },
            prefs,
            err,
        ));

        let active_section = store
            .data()
            .sidebar_section
            .clone()
            .filter(|sec| match sec {
                SidebarSection::Project(id) => projects.iter().any(|p| p.entry.id == *id),
                _ => true,
            })
            .or_else(|| {
                store
                    .data()
                    .projects
                    .first()
                    .map(|p| SidebarSection::Project(p.id))
            })
            .unwrap_or(SidebarSection::Devices);

        let (event_tx, event_rx) = workspace_channel();
        let hw_tx = event_tx.clone();
        let monitor = DeviceMonitor::new(move || hw_tx.post(|w, _| w.refresh_hardware()));

        let mut ws = Self {
            store,
            projects,
            active_section,
            device_flash: false,
            tool_log: output::ConsoleTabState::new(
                tekmor_workbench::console_buffer::ConsoleMode::Build,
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
            updater: AppUpdaterState::new(
                env!("CARGO_PKG_VERSION"),
                option_env!("TEKMOR_UPDATE_MANIFEST_URL").map(str::to_string),
                option_env!("TEKMOR_UPDATE_PUBLIC_KEY").map(str::to_string),
            ),
            active_task: None,
            terminal_sessions: ProjectTerminalSessions::default(),
            pending_confirmation: None,
            pending_option_bytes: None,
            pending_toolchain_modal: None,
            status_notice: None,
            notice_seq: 0,
            event_tx,
            _device_monitor: Some(monitor),
            event_task: None,
        };

        if let SidebarSection::Project(id) = ws.active_section {
            ws.load_project(id, cx);
        }
        ws.refresh_hardware();
        // Test windows use synthetic projects and must never invoke a host toolchain.
        #[cfg(not(test))]
        ws.refresh_tool_status(cx);

        if ws.store.data().auto_check_updates && ws.updater.can_check() {
            ws.check_for_updates(cx);
        }

        ws.event_task = Some(cx.spawn(async move |this, cx| {
            while let Some(batch) = event_rx.recv_batch().await {
                let ok = this.update(cx, |ws, cx| {
                    for ev in batch {
                        ev(ws, cx);
                    }
                    cx.notify();
                });
                if ok.is_err() {
                    break;
                }
            }
        }));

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

    fn tool_log_sink(&self) -> ToolLog {
        let tx = self.event_tx.clone();
        Arc::new(move |chunk| {
            let line = chunk.to_string();
            tx.post(move |w, _| w.tool_log.append_stream(&line));
        })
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
        });
        (id, cancel)
    }

    pub fn project(&self, id: Uuid) -> Option<&ProjectState> {
        self.projects.iter().find(|p| p.entry.id == id)
    }

    pub fn project_mut(&mut self, id: Uuid) -> Option<&mut ProjectState> {
        self.projects.iter_mut().find(|p| p.entry.id == id)
    }

    fn serial_project_mut(&mut self, id: Uuid, session: Uuid) -> Option<&mut ProjectState> {
        self.projects
            .iter_mut()
            .find(|p| p.entry.id == id && p.serial.connection_id == Some(session))
    }

    pub fn console_tab(
        &self,
        kind: ConsoleKind,
        project_id: Option<Uuid>,
    ) -> Option<&output::ConsoleTabState> {
        if kind == ConsoleKind::ToolLog {
            return Some(&self.tool_log);
        }
        self.project(project_id?)?.output.tab(kind)
    }

    pub fn console_tab_mut(
        &mut self,
        kind: ConsoleKind,
        project_id: Option<Uuid>,
    ) -> Option<&mut output::ConsoleTabState> {
        if kind == ConsoleKind::ToolLog {
            return Some(&mut self.tool_log);
        }
        self.project_mut(project_id?)?.output.tab_mut(kind)
    }

    pub fn update_project_prefs(
        &mut self,
        id: Uuid,
        cx: &mut Context<'_, Self>,
        f: impl FnOnce(&mut ProjectState),
    ) {
        if let Some(p) = self.project_mut(id) {
            f(p);
            self.persist_project_prefs(id);
            cx.notify();
        }
    }

    pub fn toggle_inspector(&mut self, cx: &mut Context<'_, Self>) {
        if !matches!(self.active_section, SidebarSection::Project(id) if !id.is_nil()) {
            return;
        }
        self.store.data_mut().inspector_visible = !self.store.data().inspector_visible;
        self.save_preferences();
        cx.notify();
    }

    pub fn toggle_workbench_split(&mut self, cx: &mut Context<'_, Self>) {
        if !matches!(self.active_section, SidebarSection::Project(id) if !id.is_nil()) {
            return;
        }
        self.store.data_mut().workbench_layout.toggle_split();
        self.save_preferences();
        cx.notify();
    }

    fn default_section(&self) -> SidebarSection {
        self.store
            .data()
            .projects
            .first()
            .map_or(SidebarSection::Devices, |p| SidebarSection::Project(p.id))
    }

    pub fn active_project_id(&self) -> Option<Uuid> {
        match self.active_section {
            SidebarSection::Project(id) => Some(id),
            SidebarSection::Devices if self.device_flash => Some(Uuid::nil()),
            _ => self
                .store
                .data()
                .selected_project_id
                .filter(|id| self.project(*id).is_some()),
        }
    }

    /// Show the selected target in its project or the standalone device view.
    pub fn open_flash_target(&mut self, id: Uuid, cx: &mut Context<'_, Self>) {
        if id.is_nil() {
            self.device_flash = true;
            cx.notify();
        } else {
            self.select_section(SidebarSection::Project(id), cx);
        }
    }

    /// Standalone views never change the saved project layout.
    pub const fn active_pane(&self) -> ConsolePane {
        match self.active_section {
            SidebarSection::Project(id) if id.is_nil() => ConsolePane::Serial,
            SidebarSection::Devices if self.device_flash => ConsolePane::BuildLog,
            _ => self.store.data().workbench_layout.active_pane,
        }
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut output::ConsoleTabState> {
        if self.active_section == SidebarSection::ToolLog {
            return Some(&mut self.tool_log);
        }
        let id = self.visible_project()?.entry.id;
        let kind = ConsoleKind::from_pane(self.active_pane())?;
        self.console_tab_mut(kind, Some(id))
    }

    pub fn show_pane(
        &mut self,
        pane: tekmor_workbench::layout::ConsolePane,
        cx: &mut Context<'_, Self>,
    ) {
        if !matches!(self.active_section, SidebarSection::Project(id) if !id.is_nil()) {
            return;
        }
        self.store.data_mut().workbench_layout.select(pane, true);
        self.save_preferences();
        cx.notify();
    }

    pub fn visible_project(&self) -> Option<&ProjectState> {
        if self.device_flash {
            return self.project(Uuid::nil());
        }
        let SidebarSection::Project(id) = self.active_section else {
            return None;
        };
        self.project(id)
    }

    pub fn active_project(&self) -> Option<&ProjectState> {
        self.project(self.active_project_id()?)
    }

    pub fn select_section(&mut self, section: SidebarSection, cx: &mut Context<'_, Self>) {
        if let SidebarSection::Project(id) = section {
            if self.project(id).is_none() {
                return;
            }
            self.store.data_mut().selected_project_id = Some(id);
            if !id.is_nil() {
                let recent = &mut self.store.data_mut().recent_projects;
                recent.retain(|other| *other != id);
                recent.insert(0, id);
            }
        }
        self.store.data_mut().sidebar_section = Some(section.clone());
        self.device_flash = false;
        self.active_section = section;
        if let SidebarSection::Project(id) = self.active_section {
            self.load_project(id, cx);
        }
        self.save_preferences();
        cx.notify();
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
        if let Some(err) = p.corrupt_prefs_error.clone() {
            self.report_error(err, cx);
            return;
        }
        if id.is_nil() || !p.needs_discovery {
            return;
        }
        match CMakeBuild::project_presets(&p.entry.path) {
            Ok(names) => {
                let (names, selected) =
                    CMakeBuild::select_preset(&names, &p.prefs.configuration.cmake, true);
                p.presets = names;
                p.prefs.configuration.cmake.configure_preset = selected;
                self.persist_project_prefs(id);
                self.discover_if_ready(cx);
            }
            Err(err) => self.report_error(err, cx),
        }
    }

    fn discover_if_ready(&mut self, cx: &mut Context<'_, Self>) {
        if let SidebarSection::Project(id) = self.active_section
            && !id.is_nil()
            && !self.busy()
            && self
                .tool_status
                .as_ref()
                .is_some_and(|s| s.build_issue.is_none())
            && let Some(p) = self.projects.iter_mut().find(|p| p.entry.id == id)
            && p.corrupt_prefs_error.is_none()
            && p.needs_discovery
            && p.entry.path.join("CMakeLists.txt").is_file()
        {
            p.needs_discovery = false;
            self.run_project_workflow(id, WorkflowAction::Inspect, None, None, cx);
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
            self.select_section(SidebarSection::Project(existing.entry.id), cx);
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
        self.select_section(SidebarSection::Project(id), cx);
    }

    pub fn relocate_project(&mut self, id: Uuid, new_path: &Path, cx: &mut Context<'_, Self>) {
        if self.busy() || id.is_nil() {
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
            p.serial.disconnect();
            *p = ProjectState::new(entry, p.prefs.clone(), p.corrupt_prefs_error.clone());
            p.auto_selection
                .reset_overrides(Some(p.prefs.configuration.flash));
        }
        self.select_section(SidebarSection::Project(id), cx);
    }

    pub fn clean_project_cache(&mut self, id: Uuid, cx: &mut Context<'_, Self>) {
        if self.busy() || id.is_nil() {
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
                    Err(TekmorError::Cancelled) => {
                        w.set_banner(theme::CalloutKind::Neutral, l10n::tr("status.cancelled"));
                    }
                    Err(e) => w.report_error(e, cx),
                }
                w.discover_if_ready(cx);
            },
        );
        cx.notify();
    }

    pub fn remove_project(&mut self, id: Uuid, cx: &mut Context<'_, Self>) {
        if self.busy() || id.is_nil() {
            return;
        }
        if let Some(proj) = self.project_mut(id) {
            proj.serial.disconnect();
        }
        self.terminal_sessions.close_project(id);
        self.projects.retain(|p| p.entry.id != id);
        self.store.remove_project(id);
        if self.active_section == SidebarSection::Project(id) {
            self.select_section(self.default_section(), cx);
        } else {
            self.save_preferences();
            cx.notify();
        }
    }

    pub fn persist_project_prefs(&mut self, id: Uuid) {
        if let Some(proj) = self.projects.iter().find(|p| p.entry.id == id) {
            if let Some(err) = &proj.corrupt_prefs_error {
                self.set_banner(theme::CalloutKind::Danger, err.clone());
                return;
            }
            if let Err(err) = self.store.set_project_prefs(id, &proj.prefs) {
                self.set_banner(theme::CalloutKind::Danger, err.to_string());
                return;
            }
            self.save_preferences();
        }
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
        if self.busy() || id.is_nil() {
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
        let mut config = p.prefs.configuration.clone();
        config.cmake.toolchain_file = Some(rel.to_string());
        config.cmake.configure_preset = None;
        config.cmake.target = None;
        if let Err(e) = config.validate() {
            return self.report_error(e, cx);
        }
        p.prefs.configuration = config;
        p.targets.clear();
        p.last_artifact = None;
        p.needs_discovery = true;
        self.persist_project_prefs(id);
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
        self.save_preferences();
        cx.notify();
    }

    fn read_inventory(&mut self) -> Result<()> {
        (self.serial_devices, self.probes, self.dfu_devices) = (
            DeviceDiscovery::serial()?,
            DeviceDiscovery::probes()?,
            DeviceDiscovery::dfu_devices()?,
        );
        Ok(())
    }

    pub fn refresh_hardware(&mut self) {
        // Reconcile only a complete snapshot. An enumeration error must not
        // erase a manual selection or look like an unplug event.
        if let Err(err) = self.read_inventory() {
            self.set_banner(theme::CalloutKind::Danger, err.to_string());
            return;
        }

        let mut active_ids: HashSet<u64> = self.probes.iter().map(|p| p.id).collect();
        active_ids.extend(self.dfu_devices.iter().map(|d| d.id));
        self.chip_readings.retain_connections(&active_ids);

        let projects_len = self.projects.len();
        for idx in 0..projects_len {
            let state = self.projects[idx].selection_state();
            let monitor_connected = self.projects[idx].serial.is_connected();
            let resolved = self.projects[idx].auto_selection.resolve(
                &state,
                &self.serial_devices,
                &self.probes,
                &self.dfu_devices,
                SelectionScope::ALL,
                monitor_connected,
            );
            if resolved != state {
                let id = self.projects[idx].entry.id;
                self.projects[idx].apply_selection_state(resolved);
                self.persist_project_prefs(id);
            }
        }
    }

    pub fn refresh_tool_status(&mut self, cx: &mut Context<'_, Self>) {
        self.cube_cli = match self.cube_install.cli() {
            Ok(cli) => cli,
            Err(e) => {
                self.tool_status = None;
                self.cube_cli = None;
                return self.report_error(e, cx);
            }
        };
        let Some(cli) = self.cube_cli.clone() else {
            self.tool_status = None;
            return;
        };
        self.spawn_thread(
            move || cli.tool_status(&CancelToken::new()),
            |w, res, cx| match res {
                Ok(status) => {
                    w.tool_status = Some(status);
                    w.discover_if_ready(cx);
                }
                Err(err) => w.set_banner(theme::CalloutKind::Warning, err.to_string()),
            },
        );
        cx.notify();
    }

    pub fn refresh_online_bundles(&self, cx: &mut Context<'_, Self>) {
        let Some(cli) = self.cube_cli.clone() else {
            return;
        };
        let log = self.tool_log_sink();
        self.spawn_thread(
            move || cli.latest_online_bundles(&CancelToken::new(), &log),
            |w, res, _| match res {
                Ok(bundles) => w.online_bundles = bundles,
                Err(err) => w.set_banner(theme::CalloutKind::Warning, err.to_string()),
            },
        );
        cx.notify();
    }

    fn spawn_toolchain_op(
        &mut self,
        label: String,
        cx: &mut Context<'_, Self>,
        op: impl FnOnce(&CancelToken, &ToolLog) -> Result<()> + Send + 'static,
    ) {
        if self.busy() {
            return;
        }
        let (task_id, cancel) = self.start_task(label, None, true);
        let log = self.tool_log_sink();
        self.spawn_thread(
            move || op(&cancel, &log),
            move |w, result, cx| {
                if w.active_task.as_ref().is_some_and(|t| t.id == task_id) {
                    w.active_task = None;
                }
                if let Err(err) = result {
                    w.set_banner(theme::CalloutKind::Danger, err.to_string());
                } else {
                    w.set_banner(
                        theme::CalloutKind::Success,
                        l10n::tr("tools.status.installed"),
                    );
                    w.refresh_tool_status(cx);
                }
            },
        );
        cx.notify();
    }

    pub fn bootstrap_cube_cli(&mut self, cx: &mut Context<'_, Self>) {
        let install_dir = self.cube_install.directory.clone();
        self.spawn_toolchain_op(l10n::tr("cube.installInTools"), cx, move |cancel, log| {
            CubeInstallation::new(install_dir).install(cancel, log)
        });
    }

    pub fn prepare_all_tools(&mut self, cx: &mut Context<'_, Self>) {
        let Some(cli) = self.cube_cli.clone() else {
            return self.bootstrap_cube_cli(cx);
        };
        self.spawn_toolchain_op(
            l10n::tr("tools.action.installMissing"),
            cx,
            move |cancel, log| cli.prepare_all_tools(cancel, log),
        );
    }

    pub fn request_bundle_update(
        &mut self,
        bundle: &CubeBundle,
        target_version: &str,
        cx: &mut Context<'_, Self>,
    ) {
        if bundle.name == "gnu-tools-for-stm32"
            && bundle.installed
            && let (Some(cur_m), Some(new_m)) = (
                CubeCLI::major_version(&bundle.version),
                CubeCLI::major_version(target_version),
            )
            && new_m > cur_m
        {
            self.pending_toolchain_modal = Some(PendingToolchainModal::GccMajorUpgrade {
                name: bundle.name.clone(),
                target_version: target_version.to_string(),
                current_major: cur_m,
                new_major: new_m,
            });
            cx.notify();
            return;
        }
        self.execute_bundle_update(bundle.name.clone(), target_version.to_string(), cx);
    }

    pub fn execute_bundle_update(
        &mut self,
        name: String,
        version: String,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(cli) = self.cube_cli.clone() else {
            return;
        };
        self.spawn_toolchain_op(format!("{name} -> {version}"), cx, move |cancel, log| {
            cli.update_bundle(&name, &version, cancel, log)
        });
    }

    pub fn execute_restore_bundle(
        &mut self,
        previous: CubeBundle,
        current: CubeBundle,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(cli) = self.cube_cli.clone() else {
            return;
        };
        self.spawn_toolchain_op(
            format!("{} -> {}", previous.name, previous.version),
            cx,
            move |cancel, log| cli.restore_previous_bundle(&previous, &current, cancel, log),
        );
    }

    pub fn execute_remove_obsolete(
        &mut self,
        bundles: Vec<CubeBundle>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(cli) = self.cube_cli.clone() else {
            return;
        };
        self.spawn_toolchain_op(
            l10n::tr("tools.action.removeOldVersions"),
            cx,
            move |cancel, log| cli.remove_obsolete_bundles(&bundles, cancel, log),
        );
    }

    pub fn toggle_serial_monitor(&mut self, project_id: Uuid, cx: &mut Context<'_, Self>) {
        let Some(proj) = self.project_mut(project_id) else {
            return;
        };
        if proj.serial.paused_port_to_resume.is_some() {
            return;
        }
        if proj.serial.is_connected() {
            proj.serial.disconnect();
            proj.output
                .serial
                .append_direct(&l10n::tr("action.disconnect"), LineKind::Info);
            cx.notify();
            return;
        }
        let Some(port_id) = proj.prefs.selected_monitor_port.clone() else {
            self.set_banner(
                theme::CalloutKind::Warning,
                l10n::tr("error.selectMonitorSerial"),
            );
            cx.notify();
            return;
        };
        let Some(device) = self
            .serial_devices
            .iter()
            .find(|d| d.id == port_id)
            .cloned()
        else {
            self.set_banner(theme::CalloutKind::Warning, l10n::tr("issue.noSerialPort"));
            cx.notify();
            return;
        };
        let tx_rx = self.event_tx.clone();
        let tx_disc = self.event_tx.clone();
        let session = Uuid::new_v4();
        let Some(proj) = self.project_mut(project_id) else {
            return;
        };
        let settings = proj.prefs.configuration.serial.clone();
        match proj.serial.connect(
            session,
            &device,
            &settings,
            move |bytes| {
                let bytes = bytes.to_vec();
                tx_rx.post(move |w, _| {
                    if let Some(proj) = w.serial_project_mut(project_id, session) {
                        let decoded = proj
                            .serial
                            .decode_received_bytes(&bytes, proj.prefs.receive_format);
                        if !decoded.is_empty() {
                            proj.output.serial.append_stream(&decoded);
                        }
                    }
                });
            },
            move |reason| {
                let reason = reason.to_string();
                tx_disc.post(move |w, _| {
                    if let Some(proj) = w.serial_project_mut(project_id, session) {
                        proj.serial.disconnect();
                        proj.output.serial.append_direct(&reason, LineKind::Warning);
                    }
                });
            },
        ) {
            Ok(()) => {
                proj.output.serial.append_direct(
                    &format!("{} {}", l10n::tr("accessibility.connected"), device.label),
                    LineKind::Success,
                );
            }
            Err(err) => {
                self.set_banner(theme::CalloutKind::Danger, err.to_string());
            }
        }
        cx.notify();
    }

    pub fn send_serial_command(
        &mut self,
        project_id: Uuid,
        command: SerialCommand,
        cx: &mut Context<'_, Self>,
    ) -> Option<gpui_kit::Task<bool>> {
        let proj = self.project_mut(project_id)?;
        let encoded = match command.payload() {
            Ok(bytes) => bytes,
            Err(e) => {
                self.report_error(e, cx);
                return None;
            }
        };
        let (session, port) = proj.serial.begin_send()?;
        cx.notify();
        let write = cx.background_executor().spawn(async move {
            port.send(&encoded)?;
            Result::Ok(encoded)
        });
        Some(cx.spawn(async move |this, cx| {
            let result = write.await;
            this.update(cx, |w, cx| {
                let Some(proj) = w.serial_project_mut(project_id, session) else {
                    return false;
                };
                proj.serial.sending = false;
                cx.notify();
                match result {
                    Ok(bytes) => {
                        proj.serial.record_sent(bytes.len());
                        proj.output
                            .serial
                            .append_direct(&command.echo_text(&bytes), LineKind::Tx);
                        true
                    }
                    Err(e) => {
                        w.report_error(e, cx);
                        false
                    }
                }
            })
            .unwrap_or(false)
        }))
    }

    fn check_connection(
        selected: &ChipConnection,
        confirmed: Option<&ChipConnection>,
    ) -> Result<()> {
        if confirmed.is_some_and(|c| c != selected) || !selected.present()? {
            return Err(TekmorError::tr("error.confirmedTargetChanged"));
        }
        Ok(())
    }

    pub fn run_project_workflow(
        &mut self,
        project_id: Uuid,
        action: WorkflowAction,
        confirmed: Option<ConfirmedTarget>,
        explicit_connection: Option<&ChipConnection>,
        cx: &mut Context<'_, Self>,
    ) {
        if self.busy() {
            return;
        }
        let Some(project) = self.project(project_id) else {
            return;
        };
        if let Some(err) = project.corrupt_prefs_error.clone() {
            return self.report_error(err, cx);
        }
        let building = matches!(
            action,
            WorkflowAction::Build
                | WorkflowAction::Run
                | WorkflowAction::Inspect
                | WorkflowAction::Reconfigure
        );
        if building && project_id.is_nil() {
            return self.report_error(l10n::tr("core.workflow.openProjectFirst"), cx);
        }
        let needs_hardware = !building || matches!(action, WorkflowAction::Run);
        let selected_conn = if needs_hardware {
            let connection = match self.resolve_project_connection_for(project_id) {
                Ok((conn, _)) => conn,
                Err(e) => return self.report_error(e, cx),
            };
            if let Err(e) = Self::check_connection(&connection, explicit_connection) {
                return self.report_error(e, cx);
            }
            if matches!(action, WorkflowAction::ResetTarget)
                && connection.flash_method() != FlashMethod::Swd
            {
                return self.report_error(l10n::tr("core.cube.requiresSWD"), cx);
            }
            self.pause_uart(&connection);
            Some(connection)
        } else {
            None
        };
        if !project_id.is_nil() && !matches!(action, WorkflowAction::Inspect) {
            self.store
                .data_mut()
                .workbench_layout
                .select(tekmor_workbench::layout::ConsolePane::BuildLog, true);
        }
        let cube = self.cube_cli.clone();
        let Some(proj) = self.project_mut(project_id) else {
            return;
        };
        if building {
            proj.needs_discovery = false;
        }
        proj.last_flash_progress = None;
        proj.started_application = false;
        let context = WorkflowContext {
            project: (!project_id.is_nil()).then(|| proj.entry.path.clone()),
            configuration: proj.prefs.configuration.clone(),
            cube,
            confirmed_target: confirmed,
            target_connection: selected_conn,
        };
        let snapshot_sel = proj.selection_state();
        let (task_id, cancel) = self.start_task(l10n::tr("status.preparing"), None, false);

        let snapshot_devices = self.serial_devices.clone();
        let snapshot_probes = self.probes.clone();
        let snapshot_dfu = self.dfu_devices.clone();
        let cli_opt = self.cube_cli.clone();
        let tx = self.event_tx.clone();

        std::thread::spawn(move || {
            let inspecting = matches!(action, WorkflowAction::Inspect);
            let tx_log = tx.clone();
            let log: ToolLog = Arc::new(move |chunk| {
                let line = chunk.to_string();
                tx_log.post(move |w, _| {
                    if !inspecting && let Some(proj) = w.project_mut(project_id) {
                        proj.output.build.append_stream(&line);
                    }
                    w.tool_log.append_stream(&line);
                });
            });

            let interaction = HostInteraction {
                task_id,
                project_id,
                devices: snapshot_devices,
                probes: snapshot_probes,
                dfu: snapshot_dfu,
                sel: snapshot_sel,
                cli: cli_opt,
                tx,
            };

            let result =
                STM32Workflow::new().execute(action, &context, &interaction, &cancel, &log);
            interaction
                .tx
                .post(move |w, cx| w.finish_workflow(task_id, project_id, result, cx));
        });
        cx.notify();
    }

    fn pause_uart(&mut self, connection: &ChipConnection) {
        if let ChipConnection::Uart(dev) = connection {
            for p in &mut self.projects {
                p.serial.pause_for_flash(Some(&dev.id));
            }
        }
    }

    pub fn resume_uart(&mut self, cx: &mut Context<'_, Self>) {
        let mut resume = Vec::new();
        for p in &mut self.projects {
            if let Some(port) = p.serial.take_paused_port_to_resume()
                && p.prefs.selected_monitor_port.as_ref() == Some(&port)
                && !p.serial.is_connected()
            {
                resume.push(p.entry.id);
            }
        }
        for id in resume {
            self.toggle_serial_monitor(id, cx);
        }
    }

    pub fn dismiss_confirmation(&mut self, cx: &mut Context<'_, Self>) {
        if self.pending_confirmation.take().is_some() {
            self.resume_uart(cx);
            cx.notify();
        }
    }

    pub fn request_confirmed_safety_action(
        &mut self,
        project_id: Uuid,
        action: PendingSafetyAction,
        cx: &mut Context<'_, Self>,
    ) {
        if self.busy() {
            return;
        }
        let Some(cli) = self.cube_cli.clone() else {
            return self.report_error(l10n::tr("core.workflow.requireCube"), cx);
        };
        if let PendingSafetyAction::FlashFile { file, .. } = &action
            && !file.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                ["bin", "elf", "axf", "hex", "out"]
                    .iter()
                    .any(|fmt| e.eq_ignore_ascii_case(fmt))
            })
        {
            return self.report_error(l10n::tr("core.image.invalidFile"), cx);
        }
        let conn = match self.resolve_project_connection_for(project_id) {
            Ok((c, _)) => c,
            Err(e) => return self.report_error(e, cx),
        };
        let Some(p) = self.project(project_id) else {
            return;
        };
        if let Some(err) = p.corrupt_prefs_error.clone() {
            return self.report_error(err, cx);
        }
        if let Err(e) = p.prefs.configuration.validate() {
            return self.report_error(e, cx);
        }
        let options = p.prefs.configuration.flash_options.clone();
        self.pause_uart(&conn);
        let (task_id, cancel) = self.start_task(
            l10n::tr("status.readingChip"),
            Some(WorkflowStage::ReadingChip),
            false,
        );
        let log = self.tool_log_sink();
        self.spawn_thread(
            move || {
                CubeProgrammer::new(cli)
                    .identify_target(&conn, &options, &cancel, &log)
                    .and_then(|chip| {
                        cancel.check()?;
                        Ok((conn, chip))
                    })
            },
            move |w, result, cx| {
                w.finish_safety_identification(task_id, project_id, action, result, cx);
            },
        );
        cx.notify();
    }

    fn spawn_chip_read<T: Send + 'static>(
        &mut self,
        conn: ChipConnection,
        cx: &mut Context<'_, Self>,
        work: impl FnOnce(
            CubeProgrammer,
            &ChipConnection,
            &tekmor_core::project::FlashOptions,
            &CancelToken,
            &ToolLog,
        ) -> T
        + Send
        + 'static,
        finish: impl FnOnce(&mut Self, u64, T) + Send + 'static,
    ) {
        let Some(cli) = self.cube_cli.clone() else {
            return self.report_error(l10n::tr("core.workflow.requireCube"), cx);
        };
        let id = conn.id();
        if self.busy() || !self.reading_chips.insert(id) {
            return;
        }
        let options = self
            .active_project()
            .map_or_else(tekmor_core::project::FlashOptions::default, |p| {
                p.prefs.configuration.flash_options.clone()
            });
        let log = self.tool_log_sink();
        self.spawn_thread(
            move || {
                work(
                    CubeProgrammer::new(cli),
                    &conn,
                    &options,
                    &CancelToken::new(),
                    &log,
                )
            },
            move |w, res, _| {
                w.reading_chips.remove(&id);
                finish(w, id, res);
            },
        );
        cx.notify();
    }

    pub fn read_chip_info(&mut self, conn: ChipConnection, cx: &mut Context<'_, Self>) {
        self.spawn_chip_read(
            conn,
            cx,
            |prog, conn, options, cancel, log| match prog.read(conn, options, cancel, log) {
                Ok(chip) => ChipReadStatus::Ready(chip),
                Err(err) => ChipReadStatus::Failed(err.to_string()),
            },
            |w, id, status| {
                w.chip_readings.insert(id, status);
            },
        );
    }

    pub fn read_option_bytes(&mut self, conn: ChipConnection, cx: &mut Context<'_, Self>) {
        self.spawn_chip_read(
            conn,
            cx,
            |prog, conn, options, cancel, log| {
                let chip = prog.read(conn, options, cancel, log)?;
                let info = prog.read_option_bytes(conn, options, cancel, log)?;
                Ok((chip, info))
            },
            |w, _, res: Result<(ChipInformation, OptionBytesInfo)>| match res {
                Ok((chip, info)) => {
                    w.pending_option_bytes = Some(PendingOptionBytes { chip, info });
                }
                Err(err) => w.set_banner(theme::CalloutKind::Danger, err.to_string()),
            },
        );
    }

    pub fn check_for_updates(&mut self, cx: &mut Context<'_, Self>) {
        if !self.updater.can_check() {
            return;
        }
        let Some(public_key_b64) = self.updater.public_key_b64.clone() else {
            self.updater.status = UpdateStatus::Unavailable;
            return;
        };
        self.updater.status = UpdateStatus::Checking;
        let manifest_url = self.updater.manifest_url.clone();
        let current = self.updater.current_version.clone();
        self.spawn_thread(
            move || updater::check_for_updates(&manifest_url, &public_key_b64, &current),
            |w, res, _| match res {
                Ok(availability) => {
                    w.updater.status = UpdateStatus::Idle;
                    let skipped = w.store.data().skipped_update_version.as_deref();
                    let suppressed = match &availability {
                        UpdateAvailability::Downloadable { version, .. }
                        | UpdateAvailability::Announcement { version, .. } => {
                            skipped == Some(version.as_str())
                        }
                        UpdateAvailability::UpToDate => false,
                    };
                    w.updater.availability = (!suppressed).then_some(availability);
                }
                Err(failure) => w.updater.status = UpdateStatus::Failed(failure),
            },
        );
        cx.notify();
    }

    pub fn download_and_stage_update(
        &mut self,
        version: String,
        artifact: ReleaseArtifact,
        cx: &mut Context<'_, Self>,
    ) {
        let cancel = CancelToken::new();
        self.updater.status = UpdateStatus::Downloading {
            received: 0,
            expected: (artifact.size > 0).then_some(artifact.size),
        };
        let tx_prog = self.event_tx.clone();
        self.spawn_thread(
            move || {
                updater::download_and_verify_artifact(&artifact, &version, &cancel, |done, exp| {
                    tx_prog.post(move |w, _| {
                        w.updater.status = UpdateStatus::Downloading {
                            received: done,
                            expected: exp,
                        };
                    });
                })
            },
            |w, res, _| match res {
                Ok(path) => {
                    w.updater.staged_package = Some(path);
                    w.updater.status = UpdateStatus::WaitingToRestart;
                }
                Err(failure) => w.updater.status = UpdateStatus::Failed(failure),
            },
        );
        cx.notify();
    }

    pub fn launch_update(&mut self, cx: &mut Context<'_, Self>) {
        if self.busy() || !self.updater.can_restart() {
            return;
        }
        let Some(path) = self.updater.staged_package.clone() else {
            return;
        };
        self.updater.status = UpdateStatus::Installing;
        self.spawn_thread(
            move || updater::launch_staged_installer(&path),
            |w, result, _| match result {
                Ok(()) => {
                    w.updater.staged_package = None;
                    w.updater.availability = None;
                    w.updater.status = UpdateStatus::Idle;
                    w.set_banner(
                        theme::CalloutKind::Success,
                        l10n::tr("settings.updates.opened"),
                    );
                }
                Err(e) => w.updater.status = UpdateStatus::Failed(e),
            },
        );
        cx.notify();
    }

    pub fn stop_active_task(&mut self, cx: &mut Context<'_, Self>) {
        if let Some(ref task) = self.active_task
            && !matches!(
                task.stage,
                Some(WorkflowStage::Writing | WorkflowStage::Erasing)
            )
        {
            task.cancel.cancel();
            cx.notify();
        }
    }

    pub fn prepare_for_quit(&mut self, cx: &mut Context<'_, Self>) -> bool {
        if matches!(self.updater.status, UpdateStatus::Installing) {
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
        self.stop_active_task(cx);
        for proj in &mut self.projects {
            proj.serial.disconnect();
        }
        self.terminal_sessions.stop_all_bounded();
        true
    }

    pub fn set_banner(&mut self, kind: theme::CalloutKind, msg: String) {
        self.status_notice = Some((kind, msg));
        self.notice_seq = self.notice_seq.wrapping_add(1);
    }

    pub fn add_snippet(&mut self, snippet: SerialSnippet, cx: &mut Context<'_, Self>) {
        self.store.data_mut().serial_snippets.push(snippet);
        self.save_preferences();
        cx.notify();
    }

    pub fn remove_snippet(&mut self, id: Uuid, cx: &mut Context<'_, Self>) {
        self.store.data_mut().serial_snippets.retain(|s| s.id != id);
        self.save_preferences();
        cx.notify();
    }

    pub fn resolve_project_connection_for(&self, id: Uuid) -> Result<(ChipConnection, usize)> {
        let proj = self
            .project(id)
            .ok_or_else(|| TekmorError::tr("core.workflow.openProjectFirst"))?;
        let sel = proj.selection_state();
        select_connection_from_inventory(
            proj.prefs.configuration.flash,
            &sel,
            &self.serial_devices,
            &self.probes,
            &self.dfu_devices,
        )
    }

    fn handle_workflow_event(&mut self, task_id: Uuid, project_id: Uuid, event: WorkflowEvent) {
        let Some(task) = self.active_task.as_mut().filter(|task| task.id == task_id) else {
            return;
        };
        match &event {
            WorkflowEvent::Stage(stage) => {
                task.stage = Some(stage.clone());
                task.blocks_quit = matches!(stage, WorkflowStage::Writing | WorkflowStage::Erasing);
            }
            WorkflowEvent::WriteEnded => {
                task.blocks_quit = false;
                task.stage = None;
            }
            _ => {}
        }
        if let WorkflowEvent::ChipRead(conn, chip) = event {
            self.chip_readings
                .insert(conn.id(), ChipReadStatus::Ready(*chip));
            return;
        }
        let Some(proj) = self.project_mut(project_id) else {
            return;
        };
        match event {
            WorkflowEvent::ApplicationStarted => proj.started_application = true,
            WorkflowEvent::ClearArtifact => {
                proj.last_artifact = None;
                proj.firmware_usage = None;
            }
            WorkflowEvent::Presets { names, selected } => {
                proj.presets = names;
                proj.prefs.configuration.cmake.configure_preset = selected;
                proj.targets.clear();
                self.persist_project_prefs(project_id);
            }
            WorkflowEvent::Targets { names, selected } => {
                proj.targets = names;
                proj.prefs.configuration.cmake.target = selected;
                self.persist_project_prefs(project_id);
            }
            WorkflowEvent::BuiltArtifact { path, usage } => {
                proj.last_artifact = Some(path);
                if let Some(u) = usage {
                    proj.firmware_usage = Some(u);
                }
            }
            WorkflowEvent::FirmwareUsage(usage) => proj.firmware_usage = Some(usage),
            WorkflowEvent::FlashProgress(fp) => proj.last_flash_progress = Some(fp),
            _ => {}
        }
    }

    fn finish_workflow(
        &mut self,
        task_id: Uuid,
        project_id: Uuid,
        result: Result<WorkflowOutcome>,
        cx: &mut Context<'_, Self>,
    ) {
        if self.active_task.as_ref().is_none_or(|t| t.id != task_id) {
            return;
        }
        self.active_task = None;
        if let Some(p) = self.project_mut(project_id) {
            match result {
                Ok(outcome) => {
                    let kind = if outcome == WorkflowOutcome::AwaitingTarget {
                        LineKind::Warning
                    } else {
                        LineKind::Success
                    };
                    let text = match outcome {
                        WorkflowOutcome::Inspected(_) => String::new(),
                        WorkflowOutcome::AwaitingTarget => l10n::tr("status.selectTarget"),
                        WorkflowOutcome::Built(path) => {
                            l10n::tr_args("status.buildComplete", &[&path.display().to_string()])
                        }
                        WorkflowOutcome::TargetReset => l10n::tr("status.targetReset"),
                        WorkflowOutcome::FlashErased => l10n::tr("status.flashErased"),
                        WorkflowOutcome::FlashDumped { path, .. } => {
                            l10n::tr_args("status.flashDumped", &[&path.display().to_string()])
                        }
                        WorkflowOutcome::Flashed if p.started_application => {
                            l10n::tr("status.verifiedAndStarted")
                        }
                        WorkflowOutcome::Flashed
                            if p.last_flash_progress.is_some_and(|fp| {
                                fp.reset == tekmor_core::error::ResetState::Confirmed
                            }) =>
                        {
                            l10n::tr("status.verifiedAndReset")
                        }
                        WorkflowOutcome::Flashed => l10n::tr("status.verifiedNeedsReset"),
                    };
                    if !text.is_empty() {
                        p.output.build.append_direct(&text, kind);
                    }
                }
                Err(TekmorError::Cancelled) => {
                    p.output
                        .build
                        .append_direct(&l10n::tr("status.cancelled"), LineKind::Info);
                }
                Err(err) => {
                    p.output
                        .build
                        .append_direct(&err.to_string(), LineKind::Error);
                    self.set_banner(theme::CalloutKind::Danger, err.to_string());
                }
            }
        }
        self.resume_uart(cx);
        self.discover_if_ready(cx);
    }

    fn finish_safety_identification(
        &mut self,
        task_id: Uuid,
        project_id: Uuid,
        action: PendingSafetyAction,
        result: Result<(ChipConnection, ChipInformation)>,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(task) = self.active_task.as_ref().filter(|t| t.id == task_id) else {
            return;
        };
        let cancelled = task.cancel.is_cancelled();
        self.active_task = None;
        if cancelled {
            self.resume_uart(cx);
            return;
        }
        match result {
            Ok((connection, chip)) => {
                let check = self
                    .resolve_project_connection_for(project_id)
                    .and_then(|(selected, _)| Self::check_connection(&selected, Some(&connection)));
                if let Err(error) = check {
                    self.resume_uart(cx);
                    return self.report_error(error, cx);
                }
                let require_bin_address = matches!(
                    &action,
                    PendingSafetyAction::FlashFile { file, .. }
                        if file.extension().is_some_and(|e| e.eq_ignore_ascii_case("bin"))
                );
                self.pending_confirmation = Some(PendingHardwareConfirmation {
                    project_id,
                    action,
                    connection,
                    chip,
                    require_bin_address,
                    address_input: String::new(),
                    error: None,
                });
            }
            Err(err) => {
                self.resume_uart(cx);
                self.report_error(err, cx);
            }
        }
    }
}

struct HostInteraction {
    task_id: Uuid,
    project_id: Uuid,
    devices: Vec<SerialDevice>,
    probes: Vec<STLinkProbe>,
    dfu: Vec<DFUDevice>,
    sel: HardwareSelectionState,
    cli: Option<CubeCLI>,
    tx: WorkspaceEventTx<BgCallback>,
}

impl WorkflowInteraction for HostInteraction {
    fn select_flash_connection(&self, method: FlashMethod) -> Result<(ChipConnection, usize)> {
        select_connection_from_inventory(method, &self.sel, &self.devices, &self.probes, &self.dfu)
    }

    fn prepare_programmer_connection(
        &self,
        connection: &ChipConnection,
        cancel: &CancelToken,
    ) -> Result<()> {
        cancel.check()?;
        let (selected, _) = select_connection_from_inventory(
            connection.flash_method(),
            &self.sel,
            &DeviceDiscovery::serial()?,
            &DeviceDiscovery::probes()?,
            &DeviceDiscovery::dfu_devices()?,
        )?;
        if &selected != connection {
            return Err(TekmorError::tr("error.confirmedTargetChanged"));
        }
        Ok(())
    }

    fn check_tools(&self, build: bool, programmer: bool, cancel: &CancelToken) -> Result<()> {
        let Some(ref cli) = self.cli else {
            return Err(TekmorError::tr("core.workflow.requireCube"));
        };
        let status = cli.tool_status(cancel)?;
        if build && let Some(issue) = status.build_issue {
            return Err(TekmorError::msg(issue));
        }
        if programmer && let Some(issue) = status.programmer_issue {
            return Err(TekmorError::msg(issue));
        }
        Ok(())
    }

    fn receive(&self, event: WorkflowEvent) {
        let (task_id, project_id) = (self.task_id, self.project_id);
        self.tx
            .post(move |w, _| w.handle_workflow_event(task_id, project_id, event));
    }
}

pub fn select_connection_from_inventory(
    method: FlashMethod,
    sel: &HardwareSelectionState,
    serial_devices: &[SerialDevice],
    probes: &[STLinkProbe],
    dfu_devices: &[DFUDevice],
) -> Result<(ChipConnection, usize)> {
    match method {
        FlashMethod::Swd => {
            if probes.is_empty() {
                return Err(TekmorError::tr("issue.noSTLink"));
            }
            let p = probes
                .iter()
                .find(|p| Some(p.id) == sel.selected_probe_id)
                .ok_or_else(|| TekmorError::tr("issue.selectSTLink"))?;
            if !p.can_identify(probes) {
                return Err(TekmorError::tr("issue.ambiguousSTLink"));
            }
            Ok((ChipConnection::Swd(p.clone()), probes.len()))
        }
        FlashMethod::Dfu => {
            if dfu_devices.is_empty() {
                return Err(TekmorError::tr("issue.noDFU"));
            }
            let d = dfu_devices
                .iter()
                .find(|d| Some(d.id) == sel.selected_dfu_id)
                .ok_or_else(|| TekmorError::tr("issue.selectDFU"))?;
            if !d.can_identify(dfu_devices) {
                return Err(TekmorError::tr("issue.ambiguousDFU"));
            }
            Ok((ChipConnection::Dfu(d.clone()), dfu_devices.len()))
        }
        FlashMethod::Uart => {
            if serial_devices.is_empty() {
                return Err(TekmorError::tr("issue.noSerialPort"));
            }
            let port = sel
                .flash_port
                .as_ref()
                .ok_or_else(|| TekmorError::tr("quickbar.selectFlashPort"))?;
            serial_devices
                .iter()
                .find(|d| &d.id == port)
                .map(|d| (ChipConnection::Uart(d.clone()), serial_devices.len()))
                .ok_or_else(|| TekmorError::tr("issue.serialDisconnected"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tekmor_core::cube_cli::OptionByteEntry;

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
            rdp_level: tekmor_core::cube_cli::RdpLevel::Level2,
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
}
