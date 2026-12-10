import Accessibility
import AppKit
import Observation
import SwiftUI
import TekmorCore
import TekmorWorkbench
import UniformTypeIdentifiers

@MainActor @Observable
final class Workspace {
  static var isHostingAppTests: Bool {
    #if DEBUG
      ProcessInfo.processInfo.environment["TEKMOR_APP_TESTS"] == "1"
    #else
      false
    #endif
  }

  enum Action {
    case inspect, reconfigure, cleanProjectCache, build, run
    case resetTarget, eraseFlash
    case dumpFlash(URL)
    case flash(URL, address: UInt64?, standalone: Bool)
    case installCube
    case installBundle(String)
    case prepareAllTools
    case updateBundles([CubeOnlineBundle])
    case restoreBundle(CubeBundle, replacing: CubeBundle)
    case cleanObsoleteBundles([CubeBundle])

    var isToolAction: Bool {
      switch self {
      case .installCube, .installBundle, .prepareAllTools, .updateBundles, .restoreBundle,
        .cleanObsoleteBundles:
        true
      case .inspect, .reconfigure, .cleanProjectCache, .build, .run, .flash, .resetTarget,
        .eraseFlash, .dumpFlash:
        false
      }
    }
  }

  enum FirmwareExportFormat {
    case hex
    case bin
  }

  @MainActor @Observable
  final class OptionBytesSession: Identifiable {
    let id = UUID()
    let connection: ChipConnection
    var loading: Bool
    var result: Result<OptionBytesInfo, TekmorError>?

    init(
      connection: ChipConnection, loading: Bool = true,
      result: Result<OptionBytesInfo, TekmorError>? = nil
    ) {
      self.connection = connection
      self.loading = loading
      self.result = result
    }
  }

  @MainActor @Observable
  final class HardwareConfirmation: Identifiable {
    enum Action {
      case flash(URL)
      case erase
    }
    let id: UUID
    let action: Action
    var connection: ChipConnection?
    let initialAddress: UInt64?

    init(
      id: UUID = UUID(), action: Action, connection: ChipConnection?, initialAddress: UInt64? = nil
    ) {
      self.id = id
      self.action = action
      self.connection = connection
      self.initialAddress = initialAddress
    }

    var binary: Bool {
      if case .flash(let file) = action { return file.pathExtension.lowercased() == "bin" }
      return false
    }
  }

  enum LogDestination {
    case build
    case tools
  }

  enum ToolActivity: Equatable {
    case installingCube
    case installingBundle(String)
    case preparingAll(includesCube: Bool, bundles: Set<String>)
    case updatingBundle(String)
    case restoringBundle(String)
    case cleaningObsoleteBundles
  }

  enum ToolConfirmation: Equatable {
    case compilerUpdate([CubeOnlineBundle], current: String, next: String)
    case restore(CubeBundle, replacing: CubeBundle)
    case removeObsolete([CubeBundle])
  }

  enum SidebarItem: Hashable {
    case project(String)
    case devices
    case tools
  }

  enum ProjectSortOrder: String, CaseIterable, Identifiable {
    case recent, added, name
    var id: Self { self }

    func title(using l10n: AppL10n) -> String {
      switch self {
      case .recent: l10n.tr(.init("sidebar.sort.recent", defaultValue: "Recently Opened"))
      case .added: l10n.tr(.init("sidebar.sort.added", defaultValue: "Date Added"))
      case .name: l10n.tr(.init("sidebar.sort.name", defaultValue: "Name (A–Z)"))
      }
    }
  }

  struct ProjectFolder: Identifiable {
    enum Tint: String, CaseIterable, Identifiable {
      case automatic, red, orange, yellow, green, blue, purple, gray
      var id: Self { self }
    }

    let path: String
    var tint: Tint
    var lastOpenedAt: Date?
    var existsOnDisk = true
    var id: String { path }
    var url: URL { URL(filePath: path, directoryHint: .isDirectory) }
    var name: String { url.lastPathComponent }
  }

  enum AppearanceMode: String, CaseIterable, Identifiable {
    case system, light, dark

    var id: Self { self }

    func title(using l10n: AppL10n) -> String {
      switch self {
      case .system: l10n.tr(.init("appearance.system", defaultValue: "System"))
      case .light: l10n.tr(.init("appearance.light", defaultValue: "Light"))
      case .dark: l10n.tr(.init("appearance.dark", defaultValue: "Dark"))
      }
    }

    var appAppearance: NSAppearance? {
      switch self {
      case .system: nil
      case .light: NSAppearance(named: .aqua)
      case .dark: NSAppearance(named: .darkAqua)
      }
    }
  }

  enum ExternalEditor: String, CaseIterable, Identifiable {
    case systemDefault
    case vsCode
    case cursor
    case zed
    case xcode

    var id: Self { self }

    func title(using l10n: AppL10n) -> String {
      switch self {
      case .systemDefault:
        l10n.tr(.init("settings.editor.systemDefault", defaultValue: "System Default"))
      case .vsCode: "Visual Studio Code"
      case .cursor: "Cursor"
      case .zed: "Zed"
      case .xcode: "Xcode"
      }
    }

    var urlScheme: String? {
      switch self {
      case .vsCode: "vscode"
      case .cursor: "cursor"
      case .zed: "zed"
      case .systemDefault, .xcode: nil
      }
    }
  }

  enum WorkspaceStatus: Equatable {
    case ready
    case preparing
    case cancelled
    case failed
    case toolsReady
    case verifyingTools
    case unavailableTools(Int)
    case installingTool(String)
    case toolInstalled(String)
    case updatingTool(String)
    case updatingToolProgress(String, current: Int, total: Int)
    case toolUpdated(String)
    case toolsUpdated
    case restoringTool(String)
    case toolRestored(String, version: String)
    case cleaningOldTools
    case oldToolsCleaned
    case configuringCMake
    case loadedTargets(Int)
    case selectTarget
    case building(String)
    case buildComplete(String)
    case checkingFirmware
    case readingChip
    case readingFlash
    case flashDumped(String)
    case writingAndVerifying
    case verifiedResetting
    case flashingUART
    case flashingSWD
    case verifiedNeedsReset
    case verifiedAndReset
    case startingApplication, verifiedAndStarted
    case resettingTarget, targetReset, erasingFlash, flashErased, projectCacheCleared
    case custom(String)

    func text(using l10n: AppL10n) -> String {
      switch self {
      case .ready: l10n.tr(.init("status.ready", defaultValue: "Ready"))
      case .preparing: l10n.tr(.init("status.preparing", defaultValue: "Preparing"))
      case .cancelled: l10n.tr(.init("status.cancelled", defaultValue: "Cancelled"))
      case .failed: l10n.tr(.init("status.failed", defaultValue: "Task failed"))
      case .toolsReady: l10n.tr(.init("status.toolsReady", defaultValue: "Toolchains ready"))
      case .verifyingTools:
        l10n.tr(.init("status.verifyingTools", defaultValue: "Checking toolchains"))
      case .unavailableTools(let count):
        l10n.tr(.init("status.unavailableTools", defaultValue: "\(count) missing components"))
      case .installingTool(let name):
        l10n.tr(.init("status.installingTool", defaultValue: "Installing \(name)"))
      case .toolInstalled(let name):
        l10n.tr(.init("status.toolInstalled", defaultValue: "Installed \(name)"))
      case .updatingTool(let name):
        l10n.tr(.init("status.updatingTool", defaultValue: "Updating \(name)"))
      case .updatingToolProgress(let name, let current, let total):
        l10n.tr(
          .init(
            "status.updatingToolProgress",
            defaultValue: "Updating \(name) (\(current)/\(total))"))
      case .toolUpdated(let name):
        l10n.tr(.init("status.toolUpdated", defaultValue: "Updated \(name)"))
      case .toolsUpdated:
        l10n.tr(.init("status.toolsUpdated", defaultValue: "Toolchains updated"))
      case .restoringTool(let name):
        l10n.tr(.init("status.restoringTool", defaultValue: "Restoring \(name)"))
      case .toolRestored(let name, let version):
        l10n.tr(.init("status.toolRestored", defaultValue: "Restored \(name) \(version)"))
      case .cleaningOldTools:
        l10n.tr(.init("status.cleaningOldTools", defaultValue: "Removing old versions"))
      case .oldToolsCleaned:
        l10n.tr(.init("status.oldToolsCleaned", defaultValue: "Old versions removed"))
      case .configuringCMake:
        l10n.tr(.init("status.configuringCMake", defaultValue: "Configuring CMake"))
      case .loadedTargets(let count):
        l10n.tr(.init("status.loadedTargets", defaultValue: "Loaded \(count) executable targets"))
      case .selectTarget:
        l10n.tr(.init("status.selectTarget", defaultValue: "Select a firmware target"))
      case .building(let target):
        l10n.tr(.init("status.building", defaultValue: "Building \(target)"))
      case .buildComplete(let elf):
        l10n.tr(.init("status.buildComplete", defaultValue: "Build complete · \(elf)"))
      case .checkingFirmware:
        l10n.tr(.init("status.checkingFirmware", defaultValue: "Inspecting firmware"))
      case .readingChip: l10n.tr(.init("status.readingChip", defaultValue: "Reading target chip"))
      case .readingFlash:
        l10n.tr(.init("status.readingFlash", defaultValue: "Reading internal Flash"))
      case .flashDumped(let filename):
        l10n.tr(.init("status.flashDumped", defaultValue: "Flash backed up · \(filename)"))
      case .writingAndVerifying:
        l10n.tr(.init("status.writingAndVerifying", defaultValue: "Writing and verifying"))
      case .verifiedResetting:
        l10n.tr(.init("status.verifiedResetting", defaultValue: "Verified, resetting target"))
      case .flashingUART:
        l10n.tr(.init("status.flashingUART", defaultValue: "Flashing via UART"))
      case .flashingSWD:
        l10n.tr(.init("status.flashingSWD", defaultValue: "Flashing via SWD"))
      case .verifiedNeedsReset:
        l10n.tr(
          .init(
            "status.verifiedNeedsReset", defaultValue: "Flashed · Manual reset required")
        )
      case .verifiedAndReset:
        l10n.tr(.init("status.verifiedAndReset", defaultValue: "Flashed and reset"))
      case .startingApplication:
        l10n.tr(.init("status.startingApplication", defaultValue: "Starting the UART application"))
      case .verifiedAndStarted:
        l10n.tr(.init("status.verifiedAndStarted", defaultValue: "Flashed and started"))
      case .resettingTarget:
        l10n.tr(.init("status.resettingTarget", defaultValue: "Resetting target"))
      case .targetReset:
        l10n.tr(.init("status.targetReset", defaultValue: "Target reset"))
      case .erasingFlash:
        l10n.tr(.init("status.erasingFlash", defaultValue: "Erasing internal Flash"))
      case .flashErased:
        l10n.tr(.init("status.flashErased", defaultValue: "Internal Flash erased"))
      case .projectCacheCleared:
        l10n.tr(.init("status.projectCacheCleared", defaultValue: "Project build cache cleared"))
      case .custom(let message): message
      }
    }
  }

  enum CubeStatusMessage: Equatable {
    case notFound
    case custom(String)

    func text(using l10n: AppL10n) -> String {
      switch self {
      case .notFound: l10n.tr(.init("cube.notFound", defaultValue: "STM32CubeCLI not found."))
      case .custom(let message): message
      }
    }
  }

  // MARK: - Navigation & Global Settings
  private(set) var sidebarSelection: SidebarItem?
  private(set) var workbench: WorkbenchLayout {
    didSet {
      guard workbench != oldValue else { return }
      do {
        preferences.set(try JSONEncoder().encode(workbench), forKey: "workbenchLayout")
      } catch {
        reportError(error.localizedDescription)
      }
    }
  }
  var activePane: ConsolePane { workbench.activePane }
  var isSplitConsole: Bool { workbench.isSplit }
  var canUseOutputCommands: Bool {
    canArrangeConsole && activePane != .terminal
  }
  var canSearchActiveConsole: Bool {
    canArrangeConsole && (activePane != .terminal || terminalSession?.terminalView != nil)
  }
  var canNavigateConsoleSearch: Bool {
    guard canSearchActiveConsole else { return false }
    switch activePane {
    case .buildLog: return !output.logSearchQuery.isEmpty
    case .serial: return !output.serialSearchQuery.isEmpty
    case .terminal: return terminalSession?.searchQuery.isEmpty == false
    }
  }
  var canClearActiveConsole: Bool { canClearConsole(activePane) }

  func canClearConsole(_ pane: ConsolePane) -> Bool {
    guard canArrangeConsole else { return false }
    switch pane {
    case .buildLog: return !output.logLines.isEmpty
    case .serial:
      return !output.serialLines.isEmpty || output.serialByteCount > 0
        || output.serialTXByteCount > 0
    case .terminal: return terminalSession?.terminalView != nil
    }
  }

  let terminals = ProjectTerminalSessions()
  var terminalSession: ProjectTerminal? { terminals.session(for: project) }
  var terminalDirectory: URL { project ?? FileManager.default.homeDirectoryForCurrentUser }
  private var showsStandaloneConsole = false

  var projectSortOrder: ProjectSortOrder {
    didSet { preferences.set(projectSortOrder.rawValue, forKey: "projectSortOrder") }
  }

  var showInspector: Bool {
    didSet { preferences.set(showInspector, forKey: "showInspector") }
  }
  var inspectorWidth: Double {
    didSet { preferences.set(inspectorWidth, forKey: "inspectorWidth") }
  }
  var followBuildLog: Bool
  var followSerial: Bool

  var appearance: AppearanceMode {
    didSet {
      preferences.set(appearance.rawValue, forKey: "appearanceMode")
      NSApplication.shared.appearance = appearance.appAppearance
    }
  }
  var language: AppLanguage {
    didSet {
      preferences.set(language.rawValue, forKey: "appLanguage")
      TekmorLocalization.language = language
    }
  }
  var consoleFontSize: Double {
    didSet { preferences.set(consoleFontSize, forKey: "consoleFontSize") }
  }
  var workbenchTextScale: Double {
    didSet { preferences.set(workbenchTextScale, forKey: "workbenchTextScale") }
  }
  var defaultFollowOutput: Bool {
    didSet {
      preferences.set(defaultFollowOutput, forKey: "defaultFollowOutput")
      followBuildLog = defaultFollowOutput
      followSerial = defaultFollowOutput
    }
  }
  var showTimestamps: Bool {
    didSet { preferences.set(showTimestamps, forKey: "showTimestamps") }
  }
  var autoReconnectSerial: Bool {
    didSet {
      preferences.set(autoReconnectSerial, forKey: "autoReconnectSerial")
      if !autoReconnectSerial { setPendingAutoReconnect(nil) }
    }
  }
  var autoMonitorAfterFlash: Bool {
    didSet {
      preferences.set(autoMonitorAfterFlash, forKey: "autoMonitorAfterFlash")
      if !autoMonitorAfterFlash { postFlashMonitor = nil }
    }
  }
  var showSerialLocalEcho: Bool {
    didSet { preferences.set(showSerialLocalEcho, forKey: "showSerialLocalEcho") }
  }
  var defaultFlashMethod: FlashMethod {
    didSet { preferences.set(defaultFlashMethod.rawValue, forKey: "defaultFlashMethod") }
  }
  var defaultBaudRate: Int {
    didSet { preferences.set(defaultBaudRate, forKey: "defaultBaudRate") }
  }
  var externalEditor: ExternalEditor {
    didSet { preferences.set(externalEditor.rawValue, forKey: "externalEditor") }
  }

  var terminalUsesManagedTools: Bool {
    didSet { preferences.set(terminalUsesManagedTools, forKey: "terminalUsesManagedTools") }
  }

  // MARK: - Project & Hardware State
  private(set) var project: URL?
  private(set) var projectFolders: [ProjectFolder] = [] {
    didSet {
      let persistedUnchanged =
        oldValue.count == projectFolders.count
        && !zip(oldValue, projectFolders).contains {
          $0.path != $1.path || $0.tint != $1.tint || $0.lastOpenedAt != $1.lastOpenedAt
        }
      guard !persistedUnchanged else { return }
      preferences.set(
        projectFolders.map { folder in
          var record: [String: String] = ["path": folder.path, "tint": folder.tint.rawValue]
          if let lastOpenedAt = folder.lastOpenedAt {
            record["lastOpenedAt"] = String(lastOpenedAt.timeIntervalSince1970)
          }
          return record
        }, forKey: "projectFolders"
      )
    }
  }
  var configuration = ProjectConfiguration() {
    didSet { saveProjectPreferences() }
  }
  private(set) var presets: [String] = []
  private(set) var targets: [String] = []
  private(set) var devices: [SerialDevice] = []
  private(set) var probes: [STLinkProbe] = []
  private(set) var dfuDevices: [DFUDevice] = []
  private(set) var selectedProbeID: UInt64?
  private(set) var selectedDFUID: UInt64?
  private var preferredDFUSerialNumber: String?
  private(set) var chipReadings = ChipReadings()
  private(set) var chipHintKeys: [UInt64: LocalizedStringResource] = [:]
  private(set) var cubeVersion: String?
  private(set) var cubeMessageState: CubeStatusMessage?
  private(set) var loadingCube = false
  private(set) var hasCheckedCube = false
  var hardwareConfirmation: HardwareConfirmation? {
    didSet { hardwareTargetRead = nil }
  }
  var optionBytesSession: OptionBytesSession? {
    didSet {
      if optionBytesSession == nil {
        optionBytesTask?.cancel()
      }
    }
  }
  private(set) var hardwareTargetRead: Result<ChipInformation, TekmorError>?
  private var identifyingHardware = false
  private(set) var serialPath: String? {
    didSet { saveSerialSelection(serialPath, key: "monitorSerialPath") }
  }
  private(set) var flashSerialPath: String? {
    didSet { saveSerialSelection(flashSerialPath, key: "flashSerialPath") }
  }
  private var serialTransmitByProject: [URL?: SerialTransmit] = [:]
  var serialCommand: SerialCommand {
    get { serialTransmitByProject[project]?.command ?? SerialCommand() }
    set {
      let previous = serialTransmitByProject[project]?.command
      serialTransmitByProject[project, default: SerialTransmit()].edit(newValue)
      if previous?.format != newValue.format || previous?.lineEnding != newValue.lineEnding {
        saveSerialPreferences()
      }
    }
  }
  private(set) var serialSnippets: [SerialSnippet] = []
  let output = WorkspaceOutput()
  enum ConsoleSearchAction { case toggle, next, previous }
  private(set) var consoleSearchAction: ConsoleSearchAction = .toggle
  private(set) var consoleSearchRequest = 0

  // MARK: - Task & Serial State
  private(set) var statusState: WorkspaceStatus = .ready
  private(set) var lastBuildDuration: Duration?
  private(set) var lastFirmwareUsage: FirmwareUsage?
  private(set) var activeFlashConnection: ChipConnection?
  var serialConnected: Bool { serialMonitor.isConnected }
  private(set) var isWaitingSerialReconnect = false
  var sendingSerial: Bool { serialMonitor.isSending }
  private(set) var discoveringTargets = false
  let appUpdater = AppUpdater()
  private(set) var running = false {
    didSet { appUpdater.setForegroundTaskRunning(running) }
  }
  private(set) var writing = false
  private(set) var choosingFile = false
  private(set) var toolActivity: ToolActivity?
  var showingToolLog = false
  private(set) var errorLogDestination: LogDestination?
  var errorMessage: String? {
    didSet {
      if errorMessage == nil { errorLogDestination = nil }
    }
  }
  private(set) var buildBundleRows: [CubeBundle] = CubeCLI.defaultBuildBundles
  private(set) var programmerBundleRows: [CubeBundle] = CubeCLI.defaultProgrammerBundles
  private(set) var previousBundles: [CubeBundle] = []
  private(set) var obsoleteBundles: [CubeBundle] = []
  private var onlineBundles: [String: CubeOnlineBundle] = [:]
  private var toolUpdateTask: Task<Void, Never>?
  var checkingToolUpdates: Bool { toolUpdateTask != nil }
  private(set) var hasCheckedToolUpdates = false
  private(set) var toolUpdateCheckError: String?
  var pendingToolConfirmation: ToolConfirmation?
  private(set) var buildToolsIssue: String?
  private(set) var programmerIssue: String?
  private(set) var lastArtifact: URL?
  private(set) var firmwareByteCount: Int?
  private(set) var firmwareFlashBytes: Int?
  private(set) var firmwareRAMBytes: Int?
  private(set) var firmwareFlashDelta: Int?
  private(set) var firmwareRAMDelta: Int?
  private(set) var firmwareSections: [FirmwareSection] = []
  private(set) var firmwareRanges: [Range<UInt64>] = []
  private(set) var toolDirectory: URL
  private(set) var copiedNotice: String?

  @ObservationIgnored private let preferences: UserDefaults
  @ObservationIgnored private let discoverSerial: () -> [SerialDevice]
  @ObservationIgnored private let discoverProbes: () -> [STLinkProbe]
  @ObservationIgnored private let discoverDFU: () -> [DFUDevice]
  private let serialMonitor: SerialMonitorSession
  @ObservationIgnored private let workflow = STM32Workflow()
  @ObservationIgnored private var hardwareSelection = HardwareAutoSelection()
  @ObservationIgnored private var hasCompletedHardwareScan = false
  @ObservationIgnored private var operation: Task<Void, Never>?
  private var optionBytesTask: Task<Void, Never>?
  @ObservationIgnored private var previousProjectBuildSizes: [String: (flash: Int?, ram: Int?)] =
    [:]
  @ObservationIgnored private var restoringProjectPreferences = false
  @ObservationIgnored private var targetDiscovery: Task<Void, Never>?
  @ObservationIgnored private var targetDiscoveryID = UUID()
  private enum PostFlashPort {
    case selected
    case previousDevice(SerialDevice)
  }
  @ObservationIgnored private var postFlashMonitor:
    (port: PostFlashPort, expires: ContinuousClock.Instant)?
  {
    didSet {
      if postFlashMonitor == nil {
        postFlashMonitorRetry?.cancel()
        postFlashMonitorRetry = nil
      }
    }
  }
  @ObservationIgnored private var postFlashMonitorRetry: Task<Void, Never>?
  @ObservationIgnored private var pendingAutoReconnect: SerialDevice?
  private typealias SerialMonitor = (device: SerialDevice, settings: SerialSettings)
  @ObservationIgnored private var pausedUARTMonitor: SerialMonitor?
  @ObservationIgnored private var uartApplicationStarted = false
  @ObservationIgnored private var artifactReadID = UUID()
  private var standaloneImage: (file: URL, address: UInt64?)?
  @ObservationIgnored private var chipTask: Task<Void, Never>?
  @ObservationIgnored private var activeChipConnection: ChipConnection?
  private var programmerAvailable: Bool { programmerIssue == nil && !loadingCube }
  @ObservationIgnored private var operationID = UUID()
  @ObservationIgnored private var noticeTask: Task<Void, Never>?
  @ObservationIgnored private var projectAvailabilityTask: Task<Void, Never>?

  init(
    preferences defaults: UserDefaults = .standard,
    discoverSerial: @escaping () -> [SerialDevice] = DeviceDiscovery.serial,
    discoverProbes: @escaping () -> [STLinkProbe] = DeviceDiscovery.probes,
    discoverDFU: @escaping () -> [DFUDevice] = DeviceDiscovery.dfuDevices,
    serialConnector: @escaping SerialMonitorSession.Connector = {
      try SerialConnection(device: $0, settings: $1, receive: $2, disconnected: $3)
    }
  ) {
    preferences = defaults
    self.discoverSerial = discoverSerial
    self.discoverProbes = discoverProbes
    self.discoverDFU = discoverDFU
    serialMonitor = SerialMonitorSession(connector: serialConnector)
    terminalUsesManagedTools = defaults.bool(forKey: "terminalUsesManagedTools")
    projectSortOrder =
      defaults.string(forKey: "projectSortOrder").flatMap(ProjectSortOrder.init(rawValue:))
      ?? .added
    let savedLayout = Result {
      guard let saved = defaults.object(forKey: "workbenchLayout") else { return WorkbenchLayout() }
      guard let data = saved as? Data else { throw CocoaError(.coderInvalidValue) }
      let layout = try JSONDecoder().decode(WorkbenchLayout.self, from: data)
      guard layout.isValid else { throw CocoaError(.coderInvalidValue) }
      return layout
    }
    switch savedLayout {
    case .success(let layout): workbench = layout
    case .failure: workbench = WorkbenchLayout()
    }
    showInspector = defaults.bool(forKey: "showInspector")
    let storedInspectorWidth = defaults.double(forKey: "inspectorWidth")
    inspectorWidth = (252.0...320.0).contains(storedInspectorWidth) ? storedInspectorWidth : 276
    let initialAppearance =
      defaults.string(forKey: "appearanceMode")
      .flatMap(AppearanceMode.init(rawValue:)) ?? .system
    appearance = initialAppearance
    // Property observers do not run during initialization. Apply the saved mode before creating windows.
    NSApplication.shared.appearance = initialAppearance.appAppearance
    let initialLanguage =
      defaults.string(forKey: "appLanguage")
      .flatMap(AppLanguage.init(rawValue:)) ?? .system
    language = initialLanguage
    TekmorLocalization.language = initialLanguage
    let storedFont = defaults.double(forKey: "consoleFontSize")
    consoleFontSize = (11.0...25.0).contains(storedFont) ? storedFont : 12.5
    let storedScale = defaults.double(forKey: "workbenchTextScale")
    workbenchTextScale = (1.0...2.0).contains(storedScale) ? storedScale : 1
    let initialFollow = defaults.object(forKey: "defaultFollowOutput") as? Bool ?? true
    defaultFollowOutput = initialFollow
    followBuildLog = initialFollow
    followSerial = initialFollow
    showTimestamps = defaults.object(forKey: "showTimestamps") as? Bool ?? true
    autoReconnectSerial = defaults.object(forKey: "autoReconnectSerial") as? Bool ?? true
    autoMonitorAfterFlash = defaults.object(forKey: "autoMonitorAfterFlash") as? Bool ?? true
    showSerialLocalEcho = defaults.object(forKey: "showSerialLocalEcho") as? Bool ?? true
    let initialFlash =
      defaults.string(forKey: "defaultFlashMethod")
      .flatMap(FlashMethod.init(rawValue:)) ?? .uart
    defaultFlashMethod = initialFlash
    let storedBaud = defaults.integer(forKey: "defaultBaudRate")
    let initialBaud = SerialSettings.baudRates.contains(storedBaud) ? storedBaud : 115200
    defaultBaudRate = initialBaud
    externalEditor =
      defaults.string(forKey: "externalEditor").flatMap(ExternalEditor.init(rawValue:))
      ?? .systemDefault

    toolDirectory =
      defaults.string(forKey: "toolDirectory")
      .map { URL(filePath: $0, directoryHint: .isDirectory) } ?? CubeInstallation.defaultDirectory

    buildToolsIssue = l10n.tr(.init("tools.checking", defaultValue: "Checking toolchains…"))
    programmerIssue = buildToolsIssue
    configuration.flash = initialFlash
    configuration.serial.baud = initialBaud
    if case .failure(let error) = savedLayout {
      reportError(error.localizedDescription)
    }
    restoreStandaloneSerialPreferences()
    guard !Self.isHostingAppTests else { return }
    projectFolders = (defaults.array(forKey: "projectFolders") as? [[String: String]] ?? [])
      .compactMap { record in
        guard let path = record["path"],
          let tint = record["tint"].flatMap(ProjectFolder.Tint.init(rawValue:))
        else { return nil }
        let lastOpenedAt = record["lastOpenedAt"].flatMap(TimeInterval.init).map {
          Date(timeIntervalSince1970: $0)
        }
        return ProjectFolder(path: path, tint: tint, lastOpenedAt: lastOpenedAt)
      }
    serialPath = defaults.string(forKey: "monitorSerialPath")
    flashSerialPath = defaults.string(forKey: "flashSerialPath")
    refreshDevices()

    if let last = defaults.string(forKey: "lastProject"),
      let folder = projectFolders.first(where: { $0.path == last })
    {
      loadProject(folder.url)
    }
    scheduleProjectAvailabilityRefresh()
    Task { await refreshToolDirectory() }
  }

  // MARK: - Computed Properties

  var l10n: AppL10n { AppL10n(language: language) }
  var locale: Locale { language.locale }
  var status: String { statusState.text(using: l10n) }
  var cubeMessage: String? { cubeMessageState?.text(using: l10n) }

  func chipMessage(for id: UInt64, fallback: String) -> String {
    chipHintKeys[id].map { l10n.tr($0) } ?? fallback
  }

  var selectedSerial: SerialDevice? { devices.first { $0.id == serialPath } }
  var canStartAction: Bool {
    !running && !choosingFile && hardwareConfirmation == nil && pendingToolConfirmation == nil
      && optionBytesSession == nil && optionBytesTask == nil && !identifyingHardware
  }
  var canSendSerial: Bool {
    serialConnected && !sendingSerial
      && (!serialCommand.input.isEmpty || serialCommand.lineEnding != .none)
  }
  var selectedFlashSerial: SerialDevice? { devices.first { $0.id == flashSerialPath } }
  var canSelectMonitorPort: Bool {
    !choosingFile && hardwareConfirmation == nil && optionBytesTask == nil && !identifyingHardware
  }
  var canToggleSerial: Bool {
    guard canSelectMonitorPort else { return false }
    if serialConnected || isWaitingSerialReconnect { return true }
    guard let device = selectedSerial,
      !serialMonitor.isClosing(device)
    else { return false }
    if case .uart(let target) = activeFlashConnection { return !target.isSamePort(as: device) }
    return true
  }
  var canChooseFirmware: Bool { canStartAction && programmerAvailable }
  var canCancelTask: Bool {
    running && !writing && operation != nil && !(isManagingTools && statusState == .verifyingTools)
  }
  var canArrangeConsole: Bool { isShowingProjectArea && hasConsoleContent }
  var canConfigureProject: Bool {
    project != nil && canStartAction && buildToolsIssue == nil && !loadingCube
  }
  var canBuildProject: Bool {
    guard let target = configuration.cmake.target else { return false }
    if let preset = configuration.cmake.configurePreset, !presets.contains(preset) { return false }
    return canConfigureProject && targets.contains(target)
  }
  var canRunProject: Bool {
    canBuildProject && canUseProgrammer
  }
  var canFlashLastArtifact: Bool {
    guard let artifact = lastArtifact else { return false }
    if standaloneImage?.file == artifact { return canChooseFirmware && !loadingCube }
    return canUseProgrammer
  }
  var canResetTarget: Bool {
    canUseProgrammer && configuration.flash == .swd
  }
  var canEraseFlash: Bool { canUseProgrammer }
  var canDumpFlash: Bool { canUseProgrammer }
  var canInspectOptionBytes: Bool {
    canUseProgrammer && (currentTarget.map(canInspectOptionBytes(for:)) ?? false)
  }
  var canExportArtifact: Bool { lastArtifact != nil && !choosingFile }

  private var canUseProgrammer: Bool {
    canStartAction && programmerIssue == nil && !loadingCube && flashSelectionIssue == nil
  }

  var serialSelectionIssue: String? {
    guard selectedSerial == nil else { return nil }
    if devices.isEmpty {
      return l10n.tr(.init("issue.noSerialPort", defaultValue: "No serial port detected"))
    }
    if serialPath != nil {
      return l10n.tr(
        .init(
          "issue.serialDisconnected",
          defaultValue: "Selected serial port disconnected; choose another"))
    }
    return l10n.tr(.init("issue.selectMonitorSerial", defaultValue: "Select a listening port"))
  }

  var flashProbe: STLinkProbe? {
    if probes.count == 1 { return probes.first }
    return probes.first { $0.id == selectedProbeID }
  }

  var probeIssue: String? {
    guard configuration.flash == .swd else { return nil }
    if probes.isEmpty {
      return l10n.tr(.init("issue.noSTLink", defaultValue: "No ST-LINK detected"))
    }
    guard let probe = flashProbe else {
      return l10n.tr(
        .init("issue.selectSTLink", defaultValue: "Select an ST-LINK probe for flashing"))
    }
    if probes.count > 1, !canIdentify(probe) {
      return l10n.tr(
        .init(
          "issue.ambiguousSTLink",
          defaultValue: "Cannot distinguish selected ST-LINK; keep only the target probe connected")
      )
    }
    return nil
  }

  var flashDFU: DFUDevice? {
    if let serialNumber = preferredDFUSerialNumber {
      let matches = dfuDevices.filter { $0.serialNumber == serialNumber }
      return matches.count == 1 ? matches.first : nil
    }
    if dfuDevices.count == 1 { return dfuDevices.first }
    return dfuDevices.first { $0.id == selectedDFUID }
  }

  var dfuIssue: String? {
    guard configuration.flash == .dfu else { return nil }
    if dfuDevices.isEmpty {
      return l10n.tr(.init("issue.noDFU", defaultValue: "No STM32 USB DFU device detected"))
    }
    guard let dfu = flashDFU else {
      return l10n.tr(
        .init("issue.selectDFU", defaultValue: "Select a USB DFU device for flashing"))
    }
    if dfuDevices.count > 1, !canIdentify(dfu) {
      return l10n.tr(
        .init(
          "issue.ambiguousDFU",
          defaultValue:
            "Cannot distinguish selected USB DFU device; keep only the target board connected"))
    }
    return nil
  }

  var flashSelectionIssue: String? {
    if configuration.flash == .swd { return probeIssue }
    if configuration.flash == .dfu { return dfuIssue }
    guard selectedFlashSerial == nil else { return nil }
    if devices.isEmpty {
      return l10n.tr(.init("issue.noSerialPort", defaultValue: "No serial port detected"))
    }
    return l10n.tr(
      flashSerialPath == nil
        ? .init("quickbar.selectFlashPort", defaultValue: "Select Flash Port")
        : .init(
          "issue.serialDisconnected",
          defaultValue: "Selected serial port disconnected; choose another"))
  }

  var flashHardwareIssue: String? { flashSelectionIssue }
  var cubeDisplayVersion: String? { cubeVersion.map(CubeCLI.displayVersion(from:)) }
  var cubeExecutablePath: String { CubeInstallation(directory: toolDirectory).executable.path }

  private var cubeCLI: CubeCLI? {
    get throws { try CubeInstallation(directory: toolDirectory).cli }
  }
  var isManagingTools: Bool { toolActivity != nil }

  var isInstallingCube: Bool {
    switch toolActivity {
    case .installingCube: true
    case .preparingAll(let includesCube, _): includesCube && cubeVersion == nil
    default: false
    }
  }

  func isInstallingBundle(_ bundle: CubeBundle) -> Bool {
    switch toolActivity {
    case .installingBundle(let name):
      return bundle.name == name
    case .preparingAll(_, let names):
      return names.contains(bundle.name)
    case .installingCube, .updatingBundle, .restoringBundle, .cleaningObsoleteBundles, nil:
      return false
    }
  }

  func isUpdatingBundle(_ bundle: CubeBundle) -> Bool {
    toolActivity == .updatingBundle(bundle.name)
  }

  func toolName(_ name: String) -> String {
    switch name {
    case "cmake": "CMake"
    case "gnu-tools-for-stm32":
      l10n.tr(.init("tools.bundle.gcc.title", defaultValue: "ARM GCC Toolchain"))
    case "ninja": "Ninja"
    case CubeCLI.programmerBundleName: "STM32CubeProgrammer"
    default: name
    }
  }

  func availableUpdate(for bundle: CubeBundle) -> CubeOnlineBundle? {
    guard bundle.installed, !bundle.version.isEmpty,
      let online = onlineBundles[bundle.name],
      CubeCLI.isNewerVersion(online.version, than: bundle.version)
    else { return nil }
    return online
  }

  var updatableTargets: [CubeOnlineBundle] {
    guard hasCheckedCube, !loadingCube, missingRequiredToolCount == 0,
      toolchainValidationIssue == nil
    else { return [] }
    return (buildBundleRows + programmerBundleRows).compactMap(availableUpdate(for:))
  }
  var updatableToolCount: Int { updatableTargets.count }

  func requestToolUpdates(_ targets: [CubeOnlineBundle]) {
    guard canStartAction, !loadingCube, !targets.isEmpty else { return }
    if let target = targets.first(where: { $0.name == "gnu-tools-for-stm32" }),
      let current = buildBundleRows.first(where: { $0.name == target.name && $0.installed }),
      let currentMajor = CubeCLI.majorVersion(of: current.version),
      let nextMajor = CubeCLI.majorVersion(of: target.version),
      nextMajor > currentMajor
    {
      pendingToolConfirmation = .compilerUpdate(
        targets, current: current.version, next: target.version)
    } else {
      start(.updateBundles(targets))
    }
  }

  func requestRestoreBundle(_ previous: CubeBundle, replacing current: CubeBundle) {
    guard canStartAction, !loadingCube, previousBundles.contains(previous),
      bundleRows.contains(current)
    else { return }
    pendingToolConfirmation = .restore(previous, replacing: current)
  }

  func requestObsoleteBundleCleanup(_ bundles: [CubeBundle]) {
    guard canStartAction, !loadingCube, !bundles.isEmpty else { return }
    pendingToolConfirmation = .removeObsolete(bundles)
  }

  func confirmPendingToolAction() {
    guard let confirmation = pendingToolConfirmation else { return }
    pendingToolConfirmation = nil
    switch confirmation {
    case .compilerUpdate(let targets, _, _): start(.updateBundles(targets))
    case .restore(let previous, let current): start(.restoreBundle(previous, replacing: current))
    case .removeObsolete(let bundles): start(.cleanObsoleteBundles(bundles))
    }
  }

  var missingBuildBundleNames: [String] {
    buildBundleRows.filter { !$0.installed }.map(\.name)
  }

  var missingProgrammerBundles: Bool {
    !programmerBundleRows.contains(where: \.installed)
  }

  var buildHasValidationIssue: Bool {
    cubeVersion != nil && missingBuildBundleNames.isEmpty && buildToolsIssue != nil && !loadingCube
  }

  var programmerHasValidationIssue: Bool {
    cubeVersion != nil && !missingProgrammerBundles && programmerIssue != nil && !loadingCube
  }

  var toolchainValidationIssue: String? {
    if buildHasValidationIssue { return buildToolsIssue }
    if programmerHasValidationIssue { return programmerIssue }
    return nil
  }

  var displayedProjectFolders: [ProjectFolder] {
    switch projectSortOrder {
    case .recent:
      projectFolders.sorted { left, right in
        switch (left.lastOpenedAt, right.lastOpenedAt) {
        case (let a?, let b?): a > b
        case (_?, nil): true
        case (nil, _?): false
        case (nil, nil): left.name.localizedStandardCompare(right.name) == .orderedAscending
        }
      }
    case .added: projectFolders
    case .name:
      projectFolders.sorted(using: KeyPathComparator(\.name, comparator: .localizedStandard))
    }
  }

  var isShowingProjectArea: Bool {
    switch sidebarSelection {
    case .project, nil: true
    case .devices, .tools: false
    }
  }

  var hasConsoleContent: Bool {
    project != nil || showsStandaloneConsole || (running && !isManagingTools)
      || !output.logLines.isEmpty
      || serialConnected
      || !output.serialLines.isEmpty
  }

  private var bundleRows: [CubeBundle] {
    Array(
      Dictionary(
        (buildBundleRows + programmerBundleRows).map { ($0.id, $0) },
        uniquingKeysWith: { first, _ in first }
      ).values)
  }
  var installedToolCount: Int {
    (cubeVersion == nil ? 0 : 1) + bundleRows.filter(\.installed).count
  }
  var totalToolCount: Int { 1 + bundleRows.count }
  var missingRequiredToolCount: Int {
    guard hasCheckedCube else { return 0 }
    return (cubeVersion == nil ? 1 : 0) + bundleRows.filter { !$0.installed }.count
  }
  var connectedDeviceCount: Int { devices.count + probes.count + dfuDevices.count }
  var isDefaultToolDirectory: Bool {
    toolDirectory.standardizedFileURL == CubeInstallation.defaultDirectory.standardizedFileURL
  }

  var serialFramingSummary: String {
    let parityCode: String =
      switch configuration.serial.parity {
      case .none: "N"
      case .even: "E"
      case .odd: "O"
      }
    return "\(configuration.serial.baud) 8\(parityCode)\(configuration.serial.stopBits)"
  }

  // MARK: - Project Actions

  func chooseProject() {
    guard canStartAction else { return }
    chooseDirectory(
      title: l10n.tr(
        .init("panel.openProject", defaultValue: "Open a project containing CMakeLists.txt"))
    ) {
      self.open($0)
    }
  }

  private func open(_ url: URL) {
    let url = url.resolvingSymlinksInPath().standardizedFileURL
    if project?.path == url.path {
      showProjectArea()
    } else if canStartAction {
      loadProject(url)
    }
  }

  private func loadProject(_ url: URL, relocating oldPath: String? = nil) {
    do {
      let manifest = url.appendingPathComponent("CMakeLists.txt").resolvingSymlinksInPath()
      let hasManifest: Bool
      do {
        hasManifest =
          try manifest.resourceValues(forKeys: [.isRegularFileKey]).isRegularFile == true
      } catch let error as CocoaError where error.code == .fileReadNoSuchFile {
        hasManifest = false
      }
      guard hasManifest else {
        updateProjectAvailability(for: url.path, exists: Self.projectDirectoryExists(at: url.path))
        throw TekmorError(
          l10n.tr(
            .init(
              "error.noCMakeLists",
              defaultValue:
                "No CMakeLists.txt found in the selected folder. Choose the project root.")))
      }
      let suggestedPresets = try proposedPresets(in: url)
      let relocationIndex = oldPath.flatMap { path in
        path == url.path ? nil : projectFolders.firstIndex { $0.path == path }
      }
      let saved =
        try ProjectPreferences.load(for: url.path, from: preferences)
        ?? relocationIndex.flatMap {
          try ProjectPreferences.load(for: projectFolders[$0].path, from: preferences)
        }
      if let index = relocationIndex {
        let previous = projectFolders[index]
        try ProjectPreferences.relocate(from: previous.path, to: url.path, in: preferences)
        if projectFolders.contains(where: { $0.path == url.path }) {
          projectFolders.remove(at: index)
        } else {
          projectFolders[index] = ProjectFolder(
            path: url.path, tint: previous.tint, lastOpenedAt: previous.lastOpenedAt)
        }
      }
      var nextConfiguration = saved?.configuration ?? defaultConfiguration()
      if nextConfiguration.cmake.configurePreset == nil,
        nextConfiguration.cmake.toolchainFile == nil
      {
        nextConfiguration.cmake.configurePreset = suggestedPresets.first
      }
      serialMonitor.cancelDeferredOpen()
      setPendingAutoReconnect(nil)
      postFlashMonitor = nil
      serialMonitor.close()
      restoringProjectPreferences = true
      errorMessage = nil
      project = url
      preferences.set(url.path, forKey: "lastProject")
      configuration = nextConfiguration
      serialPath = saved?.monitorPort
      flashSerialPath = saved?.flashPort
      preferredDFUSerialNumber = saved?.dfuSerialNumber
      selectedDFUID = nil
      if let saved {
        applyRestoredSerialPreferences(
          receiveFormat: saved.receiveFormat, sendFormat: saved.sendFormat,
          lineEnding: saved.lineEnding, snippets: saved.snippets)
      } else {
        serialPath = preferences.string(forKey: "monitorSerialPath")
        flashSerialPath = preferences.string(forKey: "flashSerialPath")
        restoreStandaloneSerialPreferences()
      }
      let selectedPreset = nextConfiguration.cmake.configurePreset.map { [$0] } ?? []
      presets = CMakeBuild.sortedPresets(suggestedPresets + selectedPreset)
      targets = []
      hardwareSelection.resetOverrides(preservingFlashMethod: saved?.configuration.flash)
      refreshDevices()
      restoringProjectPreferences = false
      saveProjectPreferences()
      if let index = projectFolders.firstIndex(where: { $0.path == url.path }) {
        projectFolders[index].lastOpenedAt = .now
        projectFolders[index].existsOnDisk = true
      } else {
        projectFolders.append(ProjectFolder(path: url.path, tint: .automatic, lastOpenedAt: .now))
      }
      scheduleProjectAvailabilityRefresh()
      output.clearLog()
      output.clearSerial()
      output.resetSearch()
      statusState = .ready
      lastArtifact = nil
      clearArtifactDetails()
      lastFirmwareUsage = nil
      lastBuildDuration = nil
      showsStandaloneConsole = false
      showProjectArea()
      if activePane == .terminal { openTerminalSession() }
      scheduleTargetDiscovery()
    } catch {
      reportError(error.localizedDescription)
    }
  }

  func closeProject() {
    guard canStartAction else { return }
    unloadProject()
  }

  private func unloadProject() {
    _ = cancelTargetDiscovery()
    serialMonitor.cancelDeferredOpen()
    setPendingAutoReconnect(nil)
    postFlashMonitor = nil
    serialMonitor.close()
    if let project { terminals.remove(project) }
    restoringProjectPreferences = true
    project = nil
    showProjectArea()
    preferences.removeObject(forKey: "lastProject")
    configuration = defaultConfiguration()
    serialPath = preferences.string(forKey: "monitorSerialPath")
    flashSerialPath = preferences.string(forKey: "flashSerialPath")
    preferredDFUSerialNumber = nil
    selectedDFUID = nil
    restoreStandaloneSerialPreferences()
    hardwareSelection.resetOverrides()
    refreshDevices()
    restoringProjectPreferences = false
    presets = []
    targets = []
    lastArtifact = nil
    clearArtifactDetails()
    lastFirmwareUsage = nil
    lastBuildDuration = nil
    output.clearLog()
    output.clearSerial()
    output.resetSearch()
    showsStandaloneConsole = false
    workbench.select(.buildLog)
    statusState = .ready
  }

  func removeProject(_ path: String) {
    if project?.path == path {
      guard canStartAction else { return }
      unloadProject()
    } else if let folder = projectFolders.first(where: { $0.path == path }) {
      terminals.remove(folder.url)
    }
    projectFolders.removeAll { $0.path == path }
  }

  func setProjectTint(_ tint: ProjectFolder.Tint, for path: String) {
    guard let index = projectFolders.firstIndex(where: { $0.path == path }) else { return }
    projectFolders[index].tint = tint
  }

  func relocateProject(_ oldPath: String) {
    guard canStartAction, projectFolders.contains(where: { $0.path == oldPath }) else { return }
    chooseDirectory(
      title: l10n.tr(
        .init("panel.relocateProject", defaultValue: "Locate project folder"))
    ) { url in
      self.relocateProject(oldPath, to: url)
    }
  }

  func relocateProject(_ oldPath: String, to url: URL) {
    guard canStartAction, projectFolders.contains(where: { $0.path == oldPath }) else { return }
    loadProject(url.resolvingSymlinksInPath().standardizedFileURL, relocating: oldPath)
  }

  func scheduleProjectAvailabilityRefresh() {
    projectAvailabilityTask?.cancel()
    projectAvailabilityTask = Task { [weak self] in
      guard let self else { return }
      await self.runProjectAvailabilityRefresh()
    }
  }

  func refreshProjectAvailability() async {
    scheduleProjectAvailabilityRefresh()
    await projectAvailabilityTask?.value
  }

  nonisolated static func projectDirectoryExists(at path: String) -> Bool {
    var isDirectory: ObjCBool = false
    return FileManager.default.fileExists(atPath: path, isDirectory: &isDirectory)
      && isDirectory.boolValue
  }

  private func updateProjectAvailability(for path: String, exists: Bool) {
    guard let index = projectFolders.firstIndex(where: { $0.path == path }) else { return }
    // Discard any in-flight snapshot taken before this direct check.
    scheduleProjectAvailabilityRefresh()
    if projectFolders[index].existsOnDisk != exists {
      projectFolders[index].existsOnDisk = exists
    }
  }

  private func runProjectAvailabilityRefresh() async {
    guard !Task.isCancelled else { return }
    let paths = projectFolders.map(\.path)
    guard !paths.isEmpty else { return }
    let scan = Task.detached(priority: .utility) {
      var result: [String: Bool] = [:]
      result.reserveCapacity(paths.count)
      for path in paths {
        if Task.isCancelled { return result }
        result[path] = Self.projectDirectoryExists(at: path)
      }
      return result
    }
    let availability = await withTaskCancellationHandler {
      await scan.value
    } onCancel: {
      scan.cancel()
    }
    guard !Task.isCancelled else { return }
    for index in projectFolders.indices {
      let path = projectFolders[index].path
      guard let exists = availability[path], projectFolders[index].existsOnDisk != exists else {
        continue
      }
      projectFolders[index].existsOnDisk = exists
    }
  }

  func openProjectInExternalEditor(_ customURL: URL? = nil) {
    guard let folder = customURL ?? project else { return }
    guard Self.projectDirectoryExists(at: folder.path) else {
      updateProjectAvailability(for: folder.path, exists: false)
      reportError(
        l10n.tr(
          .init(
            "error.projectFolderMissing",
            defaultValue: "Project folder not found. Locate or remove it from the sidebar.")
        ))
      return
    }
    if let scheme = externalEditor.urlScheme,
      let schemeURL = URL(string: "\(scheme)://"),
      let appURL = NSWorkspace.shared.urlForApplication(toOpen: schemeURL)
    {
      openItem(folder, withApplicationAt: appURL)
      return
    }
    if externalEditor == .xcode {
      openWithXcode(folder)
      return
    }
    openWithDefaultApplication(folder)
  }

  private func openItem(_ url: URL, withApplicationAt appURL: URL) {
    NSWorkspace.shared.open([url], withApplicationAt: appURL, configuration: .init()) {
      [weak self] _, error in
      guard let error else { return }
      Task { @MainActor [weak self] in
        self?.reportError(error.localizedDescription)
      }
    }
  }

  private func openWithDefaultApplication(_ url: URL) {
    NSWorkspace.shared.open(url, configuration: .init()) { [weak self] _, error in
      guard let error else { return }
      Task { @MainActor [weak self] in
        self?.reportError(error.localizedDescription)
      }
    }
  }

  private func openWithXcode(_ url: URL, line: Int? = nil) {
    let arguments = (line.map { ["--line", String($0)] } ?? []) + [url.path]
    Task { [weak self] in
      guard let self else { return }
      do {
        let result = try await CommandRunner().run(
          URL(filePath: "/usr/bin/xed"), arguments,
          environment: ProcessInfo.processInfo.environment, timeout: .seconds(15))
        try result.requireSuccess("Xcode")
      } catch is CancellationError {
        return
      } catch {
        reportError(error.localizedDescription)
        if line == nil {
          openWithDefaultApplication(url)
        } else {
          openSourceFileWithDefaultEditor(url)
        }
      }
    }
  }

  func setBuildType(_ buildType: CMakeBuildType) {
    guard canStartAction, configuration.cmake.configurePreset == nil,
      configuration.cmake.buildType != buildType
    else { return }
    configuration.cmake.buildType = buildType
    invalidateTargets()
  }

  func setSWDMode(_ mode: FlashOptions.SWDConnectMode) {
    guard canStartAction, configuration.flashOptions.swdMode != mode else { return }
    configuration.flashOptions.swdMode = mode
  }

  func setSWDFrequencyKHz(_ frequency: Int?) {
    guard canStartAction, configuration.flashOptions.swdFrequencyKHz != frequency else { return }
    if let frequency, !FlashOptions.swdFrequenciesKHz.contains(frequency) { return }
    configuration.flashOptions.swdFrequencyKHz = frequency
  }

  func setUARTFlashBaudRate(_ baudRate: Int) {
    guard canStartAction, FlashOptions.uartBaudRates.contains(baudRate),
      configuration.flashOptions.uartBaudRate != baudRate
    else { return }
    configuration.flashOptions.uartBaudRate = baudRate
  }

  func chooseCMakeToolchain() {
    guard canStartAction, let project else { return }
    let panel = NSOpenPanel()
    panel.directoryURL = project
    panel.allowedContentTypes = [UTType(filenameExtension: "cmake") ?? .text]
    panel.message = l10n.tr(
      .init(
        "panel.chooseToolchain", defaultValue: "Select a CMake toolchain file inside the project"))
    chooseFile(using: panel) { file in
      let path = file.resolvingSymlinksInPath().standardizedFileURL.path
      guard self.project == project, path.hasPrefix(project.path + "/") else { return }
      self.configuration.cmake.toolchainFile = String(path.dropFirst(project.path.count + 1))
      self.invalidateTargets()
    }
  }

  func setConfigurePreset(_ preset: String?) {
    guard canStartAction, configuration.cmake.configurePreset != preset else { return }
    var cmake = configuration.cmake
    cmake.configurePreset = preset
    if preset != nil { cmake.toolchainFile = nil }
    configuration.cmake = cmake
    invalidateTargets()
  }

  private func invalidateTargets() {
    configuration.cmake.target = nil
    targets = []
    scheduleTargetDiscovery(chooseDefaultPreset: false)
  }

  func chooseFirmware() {
    guard canChooseFirmware else { return }
    let panel = NSOpenPanel()
    panel.allowedContentTypes = UTType.firmwareOpenTypes
    panel.message = l10n.tr(
      .init("panel.chooseFirmware", defaultValue: "Select an ELF, Intel HEX, or BIN firmware file"))
    chooseFile(using: panel) { url in
      self.openFirmware(url)
    }
  }

  func acceptDrop(_ urls: [URL]) -> Bool {
    guard canStartAction, urls.count == 1, let url = urls.first, url.isFileURL else { return false }
    let type: URLResourceValues
    do {
      type = try url.resourceValues(forKeys: [.isDirectoryKey, .isRegularFileKey])
    } catch {
      reportError(error.localizedDescription)
      return false
    }
    if type.isDirectory == true {
      open(url)
      return true
    }
    guard type.isRegularFile == true,
      ["elf", "axf", "out", "hex", "bin"].contains(url.pathExtension.lowercased())
    else { return false }
    openFirmware(url)
    return true
  }

  private func openFirmware(_ file: URL, initialAddress: UInt64? = nil) {
    guard canStartAction else { return }
    hardwareConfirmation = HardwareConfirmation(
      action: .flash(file), connection: currentTarget, initialAddress: initialAddress)
  }

  func requestEraseFlash() {
    guard canEraseFlash, let connection = currentTarget else { return }
    hardwareConfirmation = HardwareConfirmation(action: .erase, connection: connection)
  }

  func requestDumpFlash() {
    guard canDumpFlash, let connection = currentTarget else { return }
    let chipPrefix = chipReadings[connection.id]?.chip?.title ?? "stm32"
    let sanitized = chipPrefix.replacingOccurrences(of: "/", with: "-")
    let dialog = NSSavePanel()
    dialog.allowedContentTypes = [.firmwareBIN, .firmwareHEX]
    dialog.nameFieldStringValue = "\(sanitized)-flash-backup.bin"
    dialog.message = l10n.tr(
      .init(
        "panel.dumpFlash",
        defaultValue: "Choose where to save the Flash backup (.bin or .hex)"))
    chooseFile(using: dialog) { destination in
      self.start(.dumpFlash(destination), targetConnection: connection)
    }
  }

  func canInspectOptionBytes(for connection: ChipConnection) -> Bool {
    guard canStartAction, programmerIssue == nil, !loadingCube else { return false }
    switch connection {
    case .swd(let probe): return canIdentify(probe)
    case .dfu(let device): return canIdentify(device)
    case .uart(let device):
      return !serialMonitor.isClosing(device)
    }
  }

  func openOptionBytes(for customConnection: ChipConnection? = nil) {
    guard let connection = customConnection ?? currentTarget,
      canInspectOptionBytes(for: connection)
    else { return }
    optionBytesSession = OptionBytesSession(connection: connection, loading: true, result: nil)
    reloadOptionBytes()
  }

  func reloadOptionBytes() {
    guard let session = optionBytesSession, optionBytesTask == nil else { return }
    let sessionID = session.id
    let connection = session.connection
    optionBytesSession?.loading = true
    optionBytesSession?.result = nil
    optionBytesTask = Task { [weak self] in
      guard let self else { return }
      defer {
        if self.optionBytesSession?.id == sessionID {
          self.optionBytesSession?.loading = false
        }
        self.optionBytesTask = nil
      }
      do {
        let info = try await self.readHardware(connection) { cube, options in
          try await cube.readOptionBytes(
            connection, options: options, log: self.logger(token: self.operationID))
        }
        guard !Task.isCancelled, self.optionBytesSession?.id == sessionID else { return }
        self.optionBytesSession?.result = .success(info)
      } catch is CancellationError {
      } catch {
        guard !Task.isCancelled, self.optionBytesSession?.id == sessionID else { return }
        self.optionBytesSession?.result = .failure(TekmorError(error.localizedDescription))
      }
    }
  }

  var identifiedHardwareChip: ChipInformation? {
    guard case .success(let chip) = hardwareTargetRead else { return nil }
    return chip
  }

  func identifyHardwareTarget(_ confirmation: HardwareConfirmation) async {
    guard hardwareConfirmation?.id == confirmation.id, let connection = confirmation.connection,
      !identifyingHardware
    else { return }

    identifyingHardware = true
    hardwareTargetRead = nil
    defer {
      identifyingHardware = false
      scheduleChipRead()
    }
    do {
      let chip = try await readHardware(
        connection,
        validateTarget: {
          try validateFlashConnection(connection, for: configuration.flash)
        },
        using: { cube, options in
          try await cube.identifyTarget(
            connection, options: options, log: logger(token: operationID))
        }
      )
      try Task.checkCancellation()
      guard hardwareConfirmation?.id == confirmation.id else { return }
      receive(.chipRead(connection, chip))
      hardwareTargetRead = .success(chip)
    } catch {
      guard !Task.isCancelled, hardwareConfirmation?.id == confirmation.id else { return }
      hardwareTargetRead = .failure(TekmorError(error.localizedDescription))
    }
  }

  private func readHardware<Value>(
    _ connection: ChipConnection,
    validateTarget: () throws -> Void = {},
    using read: (CubeProgrammer, FlashOptions) async throws -> Value
  ) async throws -> Value {
    try await withRestoredUARTMonitor {
      try Task.checkCancellation()
      if let programmerIssue { throw TekmorError(programmerIssue) }
      let cube = CubeProgrammer(cli: try requireCube())
      let reading = chipTask
      reading?.cancel()
      await reading?.value
      try Task.checkCancellation()
      try validateTarget()
      try await suspendUARTMonitor(for: connection)
      return try await read(cube, configuration.flashOptions)
    }
  }

  private func withRestoredUARTMonitor<Value>(
    _ body: () async throws -> Value
  ) async rethrows -> Value {
    // The foreground operation or inspector stays busy until its UART handoff is cleaned up.
    defer {
      resumeUARTMonitor(pausedUARTMonitor)
      pausedUARTMonitor = nil
    }
    return try await body()
  }

  private func suspendUARTMonitor(for connection: ChipConnection) async throws {
    if case .uart(let device) = connection {
      let monitor = await serialMonitor.closeForProgrammer(on: device)
      if let monitor, serialPath == monitor.device.id, configuration.serial == monitor.settings {
        pausedUARTMonitor = monitor
      }
    }
    try Task.checkCancellation()
  }

  func confirmHardwareAction(address: UInt64?) {
    guard !identifyingHardware, let confirmation = hardwareConfirmation,
      let target = confirmation.connection, let chip = identifiedHardwareChip,
      !confirmation.binary || address != nil
    else { return }
    hardwareConfirmation = nil
    refreshDevices(autoSelect: false)
    guard currentTarget == target else {
      reportError(changedTargetMessage)
      return
    }
    let confirmed = STM32Workflow.ConfirmedTarget(connection: target, chip: chip)
    switch confirmation.action {
    case .flash(let file):
      start(.flash(file, address: address, standalone: true), confirmedTarget: confirmed)
    case .erase:
      start(.eraseFlash, confirmedTarget: confirmed)
    }
  }

  private var changedTargetMessage: String {
    l10n.tr(
      .init(
        "error.confirmedTargetChanged",
        defaultValue: "The selected target changed or disconnected."))
  }

  func selectConfirmationTarget(_ connection: ChipConnection) {
    guard let confirmation = hardwareConfirmation, !identifyingHardware else { return }
    switch connection {
    case .uart(let device):
      guard devices.contains(device) else { return }
      hardwareSelection.recordManualFlashPort(device.id)
      flashSerialPath = device.id
      hardwareSelection.recordManualFlashMethod(.uart)
      configuration.flash = .uart
    case .swd(let probe):
      guard probes.contains(probe), canIdentify(probe) else { return }
      selectedProbeID = probe.id
      hardwareSelection.recordManualFlashMethod(.swd)
      configuration.flash = .swd
    case .dfu(let device):
      guard dfuDevices.contains(device), canIdentify(device) else { return }
      rememberDFU(device)
      hardwareSelection.recordManualFlashMethod(.dfu)
      configuration.flash = .dfu
    }
    confirmation.connection = connection
  }

  func targetLabel(_ connection: ChipConnection) -> String {
    switch connection {
    case .uart(let port): port.displayName
    case .swd(let probe):
      [probe.label, probe.serialNumber].compactMap { $0 }.joined(separator: " · ")
    case .dfu(let device):
      [device.label, device.serialNumber].compactMap { $0 }.joined(separator: " · ")
    }
  }

  var currentTarget: ChipConnection? {
    guard flashSelectionIssue == nil else { return nil }
    switch configuration.flash {
    case .uart: return selectedFlashSerial.map(ChipConnection.uart)
    case .swd: return flashProbe.map(ChipConnection.swd)
    case .dfu: return flashDFU.map(ChipConnection.dfu)
    }
  }

  func flashLastArtifact() {
    guard canFlashLastArtifact, let artifact = lastArtifact else { return }
    if let image = standaloneImage, image.file == artifact {
      openFirmware(artifact, initialAddress: image.address)
    } else {
      start(.flash(artifact, address: nil, standalone: false))
    }
  }

  func requestConsoleSearch(_ action: ConsoleSearchAction = .toggle) {
    guard canSearchActiveConsole else { return }
    consoleSearchAction = action
    consoleSearchRequest += 1
  }

  func showBuildLog() {
    showProjectArea()
    selectConsolePane(.buildLog)
  }

  func showToolLog() {
    showingToolLog = true
  }

  func clearToolLog() {
    output.clearToolLog()
  }

  func showSerialMonitor() {
    showProjectArea()
    if project == nil { showsStandaloneConsole = true }
    selectConsolePane(.serial)
  }

  func showTerminal() {
    showProjectArea()
    if project == nil { showsStandaloneConsole = true }
    selectConsolePane(.terminal)
  }

  func selectConsolePane(_ pane: ConsolePane) {
    workbench.select(pane)
    if pane == .terminal {
      openTerminalSession()
    } else {
      releaseTerminalFocus()
    }
  }

  func activateTerminalPane() {
    guard isShowingProjectArea, workbench.root.visiblePanes.contains(.terminal),
      terminalSession?.hasKeyboardFocus == true
    else { return }
    workbench.select(.terminal)
  }

  func activateTerminalSearch() {
    workbench.select(.terminal)
  }

  func moveConsolePane(_ pane: ConsolePane, to destination: WorkbenchLayout.Destination) {
    if workbench.move(pane, to: destination) {
      selectConsolePane(pane)
    }
  }

  func resizeConsoleSplit(_ id: UUID, fraction: Double) {
    workbench.resize(id, fraction: fraction)
  }

  func toggleSplitConsole() {
    workbench.toggleSplit()
    if activePane == .terminal {
      terminals.requestFocus()
    } else {
      releaseTerminalFocus()
    }
  }

  func mergeConsolePanes() {
    workbench.merge()
    if activePane == .terminal { terminals.requestFocus() }
  }

  func startTerminalSession() {
    terminalSession?.stop()
    workbench.select(.terminal)
    openTerminalSession(restart: true)
  }

  func stopTerminalsForQuit() -> Bool {
    terminals.stopAll()
  }

  private func openTerminalSession(restart: Bool = false) {
    do {
      let cli = terminalUsesManagedTools ? try cubeCLI : nil
      terminals.open(
        for: project, directory: terminalDirectory, restart: restart, managedTools: cli,
        useManagedPath: terminalUsesManagedTools)
    } catch {
      reportError(error.localizedDescription)
    }
  }

  private func releaseTerminalFocus() {
    terminals.releaseFocus(for: project)
  }

  private func revealConsoleOutput(_ pane: ConsolePane) {
    if terminalSession?.hasKeyboardFocus == true {
      if workbench.group(containing: pane)?.selected != .terminal {
        workbench.select(pane, activate: false)
      }
    } else {
      workbench.select(pane)
    }
  }

  func showProjectArea() {
    sidebarSelection = project.map { .project($0.path) }
  }

  func selectSidebarItem(_ item: SidebarItem) {
    guard sidebarSelection != item else { return }
    switch item {
    case .project(let path):
      guard let folder = projectFolders.first(where: { $0.path == path }) else { return }
      open(folder.url)
    case .devices:
      releaseTerminalFocus()
      sidebarSelection = item
      refreshDevices()
    case .tools:
      releaseTerminalFocus()
      sidebarSelection = item
    }
  }

  // MARK: - Build, Flash & Install Tasks

  func start(
    _ action: Action, confirmedTarget: STM32Workflow.ConfirmedTarget? = nil,
    targetConnection: ChipConnection? = nil
  ) {
    guard canStartAction else { return }
    let expectedTarget = confirmedTarget?.connection ?? targetConnection
    if let expectedTarget, expectedTarget != currentTarget {
      reportError(changedTargetMessage)
      return
    }
    let isTool = action.isToolAction
    switch action {
    case .installCube, .installBundle, .prepareAllTools, .restoreBundle, .cleanObsoleteBundles:
      guard !loadingCube else { return }
    case .updateBundles(let targets):
      guard !loadingCube, !targets.isEmpty else { return }
    case .build:
      guard canBuildProject else { return }
    case .run:
      guard canRunProject else { return }
    case .inspect, .reconfigure:
      guard canConfigureProject else { return }
    case .cleanProjectCache:
      guard project != nil else { return }
    case .resetTarget:
      guard canResetTarget else { return }
    case .eraseFlash:
      guard canEraseFlash, confirmedTarget != nil else { return }
    case .dumpFlash:
      guard canDumpFlash else { return }
    case .flash(_, _, let standalone):
      guard canChooseFirmware, !standalone || confirmedTarget != nil else { return }
    }
    let operationConnection: ChipConnection?
    switch action {
    case .run, .flash, .resetTarget, .eraseFlash, .dumpFlash:
      guard let target = expectedTarget ?? currentTarget else {
        reportError(flashSelectionIssue ?? changedTargetMessage)
        return
      }
      operationConnection = target
    default:
      operationConnection = nil
    }
    let shouldResumeDiscovery: Bool
    switch action {
    case .flash, .resetTarget, .eraseFlash, .dumpFlash: shouldResumeDiscovery = discoveringTargets
    default: shouldResumeDiscovery = isTool
    }
    let discovery = cancelTargetDiscovery()
    postFlashMonitor = nil
    uartApplicationStarted = false
    pausedUARTMonitor = nil
    let reading = chipTask
    reading?.cancel()
    let updateCheck = isTool ? toolUpdateTask : nil
    updateCheck?.cancel()
    if isTool {
      output.flushToolLog()
      output.toolLogInbox = ConsoleInbox()
    } else {
      output.flushLog()
      output.logInbox = ConsoleInbox()
    }
    operationID = UUID()
    let token = operationID
    running = true
    statusState = .preparing
    errorMessage = nil
    switch action {
    case .installCube:
      toolActivity = .installingCube
    case .installBundle(let name):
      toolActivity = .installingBundle(name)
    case .prepareAllTools:
      let missing = Set(
        missingBuildBundleNames
          + (missingProgrammerBundles ? [CubeCLI.programmerBundleName] : []))
      let all = Set(CubeCLI.defaultBuildNames + [CubeCLI.programmerBundleName])
      toolActivity = .preparingAll(
        includesCube: cubeVersion == nil, bundles: missing.isEmpty ? all : missing)
    case .updateBundles(let targets):
      toolActivity = targets.first.map { .updatingBundle($0.name) }
    case .restoreBundle(let previous, _):
      toolActivity = .restoringBundle(previous.name)
    case .cleanObsoleteBundles:
      toolActivity = .cleaningObsoleteBundles
    case .inspect, .reconfigure, .cleanProjectCache, .build, .run, .flash, .resetTarget,
      .eraseFlash, .dumpFlash:
      showProjectArea()
      revealConsoleOutput(.buildLog)
    }
    let startedAt = ContinuousClock.now
    let recordsBuildDuration: Bool =
      switch action {
      case .inspect, .reconfigure, .build, .run, .flash, .resetTarget, .eraseFlash, .dumpFlash: true
      case .cleanProjectCache, .installCube, .installBundle, .prepareAllTools, .updateBundles,
        .restoreBundle, .cleanObsoleteBundles:
        false
      }
    if !isTool { lastBuildDuration = nil }
    operation = Task { [weak self] in
      guard let self else { return }
      defer {
        if isTool {
          output.flushToolLog()
          output.toolLogInbox = ConsoleInbox()
        } else {
          output.flushLog()
          output.logInbox = ConsoleInbox()
        }
        running = false
        writing = false
        toolActivity = nil
        activeFlashConnection = nil
        pausedUARTMonitor = nil
        operation = nil
        refreshDevices()
        if shouldResumeDiscovery, targets.isEmpty { scheduleTargetDiscovery() }
        if isTool && !hasCheckedToolUpdates { _ = startToolUpdateCheck() }
      }
      do {
        await discovery?.value
        await reading?.value
        await updateCheck?.value
        try Task.checkCancellation()
        let cli: CubeCLI? =
          switch action {
          case .cleanProjectCache: nil
          default: isTool ? nil : try cubeCLI
          }
        let context = STM32Workflow.Context(
          project: project, configuration: configuration, cube: cli,
          confirmedTarget: confirmedTarget, targetConnection: operationConnection)
        try await perform(action, context: context, token: token)
        if recordsBuildDuration {
          lastBuildDuration = startedAt.duration(to: .now)
        }
      } catch is CancellationError {
        if !isTool { lastBuildDuration = nil }
        statusState = .cancelled
      } catch {
        if !isTool { lastBuildDuration = nil }
        statusState = .failed
        let errorLine =
          "\n" + l10n.tr(.init("log.errorPrefix", defaultValue: "[Error]")) + " "
          + error.localizedDescription + "\n"
        if isTool {
          output.flushToolLog()
          output.appendToolLog(errorLine)
          reportError(error.localizedDescription, logDestination: .tools)
        } else {
          output.flushLog()
          output.appendLog(errorLine)
          reportError(error.localizedDescription, logDestination: .build)
        }
      }
    }
  }

  func cancel() {
    guard canCancelTask else { return }
    operation?.cancel()
  }

  func requestQuit() -> Bool {
    if !writing {
      chipTask?.cancel()
      return true
    }
    reportError(
      l10n.tr(
        .init(
          "error.cannotQuitWhileWriting",
          defaultValue:
            "Writing, verifying, or erasing Flash. You can quit Tekmor after the task completes.")))
    return false
  }

  // MARK: - Devices & Serial

  func refreshDevices() {
    refreshDevices(autoSelect: true)
  }

  private func refreshDevices(autoSelect: Bool) {
    applyDiscoveredHardware(
      devices: discoverSerial(), probes: discoverProbes(), dfuDevices: discoverDFU(),
      autoSelect: autoSelect)
  }

  func applyDiscoveredHardware(
    devices updated: [SerialDevice], probes adapters: [STLinkProbe],
    dfuDevices dfu: [DFUDevice] = [], autoSelect: Bool = true
  ) {
    if updated != devices { devices = updated }
    if adapters != probes { probes = adapters }
    if dfu != dfuDevices { dfuDevices = dfu }

    let connected = Set(devices.map(\.registryID) + probes.map(\.id) + dfuDevices.map(\.id))
    chipReadings.retainConnections(connected)
    chipHintKeys = chipHintKeys.filter { connected.contains($0.key) }
    if let activeChipConnection, !connected.contains(activeChipConnection.id) { chipTask?.cancel() }
    if let selectedProbeID, !connected.contains(selectedProbeID) { self.selectedProbeID = nil }
    if let selectedDFUID, !connected.contains(selectedDFUID) { self.selectedDFUID = nil }

    if autoSelect {
      var scope: HardwareAutoSelection.Scope = []
      if canSelectMonitorPort && pausedUARTMonitor == nil && pendingAutoReconnect == nil {
        scope.insert(.monitor)
      }
      if canStartAction { scope.insert(.flash) }
      if !scope.isEmpty {
        let previous = HardwareAutoSelection.State(
          flashMethod: configuration.flash,
          monitorPort: serialPath,
          flashPort: flashSerialPath,
          selectedProbeID: selectedProbeID,
          selectedDFUID: selectedDFUID
        )
        var resolved = hardwareSelection.resolve(
          state: previous,
          devices: devices,
          probes: probes,
          dfuDevices: dfuDevices,
          scope: scope,
          monitorConnected: serialConnected
        )
        if preferredDFUSerialNumber != nil {
          resolved.selectedDFUID = flashDFU?.id
        }
        if resolved.monitorPort != serialPath { serialPath = resolved.monitorPort }
        if resolved.flashPort != flashSerialPath { flashSerialPath = resolved.flashPort }
        if resolved.selectedProbeID != selectedProbeID {
          selectedProbeID = resolved.selectedProbeID
        }
        if resolved.selectedDFUID != selectedDFUID {
          selectedDFUID = resolved.selectedDFUID
        }
        if resolved.flashMethod != configuration.flash {
          configuration.flash = resolved.flashMethod
        }
        if hasCompletedHardwareScan && !restoringProjectPreferences {
          announceHardwareAutoSelection(from: previous, to: resolved)
        }
      }
      hasCompletedHardwareScan = true
    }

    attemptSerialAutoReconnect()
    attemptPostFlashMonitor()
    scheduleChipRead()
  }

  private func announceHardwareAutoSelection(
    from previous: HardwareAutoSelection.State,
    to resolved: HardwareAutoSelection.State
  ) {
    if resolved.flashMethod != previous.flashMethod {
      switch resolved.flashMethod {
      case .swd:
        flashNotice(
          l10n.tr(
            .init(
              "notice.autoSwitchedSWD",
              defaultValue: "Switched flash method to ST-LINK / SWD")))
      case .dfu:
        flashNotice(
          l10n.tr(
            .init(
              "notice.autoSwitchedDFU",
              defaultValue: "Switched flash method to USB DFU")))
      case .uart:
        flashNotice(
          l10n.tr(
            .init(
              "notice.autoSwitchedUART",
              defaultValue: "Switched flash method to UART")))
      }
      return
    }
    if resolved.selectedProbeID != previous.selectedProbeID, let probe = flashProbe {
      flashNotice(
        l10n.tr(
          .init(
            "notice.autoSelectedProbe",
            defaultValue: "Selected probe \(probe.label)")))
      return
    }
    if resolved.selectedDFUID != previous.selectedDFUID, let dfu = flashDFU {
      flashNotice(
        l10n.tr(
          .init(
            "notice.autoSelectedDFU",
            defaultValue: "Selected USB DFU device \(dfu.label)")))
      return
    }
    if resolved.monitorPort != previous.monitorPort, let device = selectedSerial {
      flashNotice(
        l10n.tr(
          .init(
            "notice.autoSelectedSerial",
            defaultValue: "Selected serial port \(device.label)")))
      return
    }
    if resolved.flashPort != previous.flashPort, let device = selectedFlashSerial {
      flashNotice(
        l10n.tr(
          .init(
            "notice.autoSelectedFlashPort",
            defaultValue: "Selected UART flash port \(device.label)")))
    }
  }

  func selectProbe(_ probe: STLinkProbe) {
    guard canStartAction, probes.contains(probe) else { return }
    selectedProbeID = probe.id
    scheduleChipRead()
  }

  func useProbeForFlashing(_ probe: STLinkProbe) {
    guard canStartAction, probes.contains(probe), canIdentify(probe) else { return }
    selectedProbeID = probe.id
    setFlashMethod(.swd)
  }

  func canIdentify(_ probe: STLinkProbe) -> Bool {
    probe.canIdentify(among: probes)
  }

  func selectDFU(_ device: DFUDevice) {
    guard canStartAction, dfuDevices.contains(device), canIdentify(device) else { return }
    rememberDFU(device)
    scheduleChipRead()
  }

  func useDFUForFlashing(_ device: DFUDevice) {
    guard canStartAction, dfuDevices.contains(device), canIdentify(device) else { return }
    rememberDFU(device)
    setFlashMethod(.dfu)
  }

  private func rememberDFU(_ device: DFUDevice) {
    selectedDFUID = device.id
    preferredDFUSerialNumber = device.serialNumber
    saveProjectPreferences()
  }

  func canIdentify(_ device: DFUDevice) -> Bool {
    device.canIdentify(among: dfuDevices)
  }

  func canReadChip(_ connection: ChipConnection) -> Bool {
    guard canStartAction, chipTask == nil else { return false }
    if case .uart(let device) = connection {
      return serialMonitor.device?.isSamePort(as: device) != true
        && !serialMonitor.isClosing(device)
    }
    return true
  }

  func readChip(_ connection: ChipConnection) {
    readChip(connection, options: configuration.flashOptions)
  }

  private func readChip(_ connection: ChipConnection, options: FlashOptions) {
    guard canReadChip(connection) else { return }
    if case .swd(let probe) = connection, !canIdentify(probe) {
      let message = LocalizedStringResource(
        "chip.ambiguousProbe",
        defaultValue: "Cannot distinguish probes. Keep only the target ST-LINK connected.")
      chipHintKeys[connection.id] = message
      chipReadings[connection.id] = .failed(l10n.tr(message))
      return
    }
    if case .dfu(let device) = connection, !canIdentify(device) {
      let message = LocalizedStringResource(
        "chip.ambiguousDFU",
        defaultValue: "Cannot distinguish USB DFU devices. Keep only the target board connected.")
      chipHintKeys[connection.id] = message
      chipReadings[connection.id] = .failed(l10n.tr(message))
      return
    }
    guard programmerAvailable else {
      let message = LocalizedStringResource(
        "chip.prepareProgrammer", defaultValue: "Prepare the programming tools in Tools.")
      chipHintKeys[connection.id] = message
      chipReadings[connection.id] = .needsTool(l10n.tr(message))
      return
    }
    chipHintKeys.removeValue(forKey: connection.id)
    chipReadings[connection.id] = .reading
    activeChipConnection = connection
    chipTask = Task { [weak self] in
      guard let self else { return }
      defer {
        self.chipTask = nil
        self.activeChipConnection = nil
      }
      do {
        let cli = try self.requireCube()
        let info = try await CubeProgrammer(cli: cli).read(
          connection, options: options, log: self.logger(token: self.operationID))
        try Task.checkCancellation()
        if connection.present() {
          self.chipHintKeys.removeValue(forKey: connection.id)
          self.chipReadings[connection.id] = .ready(info)
        }
      } catch is CancellationError {
        if self.chipReadings[connection.id] == .reading { self.chipReadings[connection.id] = nil }
      } catch {
        if connection.present() {
          self.chipHintKeys.removeValue(forKey: connection.id)
          self.chipReadings[connection.id] = .failed(error.localizedDescription)
        }
      }
      if !connection.present() {
        self.chipHintKeys.removeValue(forKey: connection.id)
        self.chipReadings[connection.id] = nil
      }
    }
  }

  private func scheduleChipRead() {
    guard canStartAction, chipTask == nil else { return }
    // Probe SWD (HOTPLUG) and USB DFU bootloader automatically; UART probing sends 0x7F and is on-demand.
    let connections =
      probes.filter(canIdentify).map(ChipConnection.swd)
      + dfuDevices.filter(canIdentify).map(ChipConnection.dfu)
    var options = configuration.flashOptions
    options.swdMode = .normal
    for connection in connections where canReadChip(connection) {
      if chipReadings.shouldRead(connection.id, toolsReady: programmerAvailable) {
        readChip(connection, options: options)
        if chipTask != nil { return }
      }
    }
  }

  func setFlashMethod(_ method: FlashMethod) {
    guard canStartAction else { return }
    hardwareSelection.recordManualFlashMethod(method)
    if configuration.flash != method {
      configuration.flash = method
      scheduleChipRead()
    }
  }

  func setSerialPath(_ path: String?) {
    guard canSelectMonitorPort else { return }
    hardwareSelection.recordManualMonitorPort(path)
    setPendingAutoReconnect(nil)
    postFlashMonitor = nil
    if serialPath != path {
      serialMonitor.cancelDeferredOpen()
      pausedUARTMonitor = nil
      serialMonitor.close()
      serialPath = path
    }
  }

  func setFlashSerialPath(_ path: String?) {
    guard canStartAction else { return }
    hardwareSelection.recordManualFlashPort(path)
    if flashSerialPath != path {
      flashSerialPath = path
    }
  }

  func useSerialForFlashing(_ device: SerialDevice) {
    guard canStartAction, devices.contains(device) else { return }
    setFlashSerialPath(device.id)
    setFlashMethod(.uart)
  }

  func openSerialMonitor(for device: SerialDevice) {
    if selectedSerial?.id != device.id {
      setSerialPath(device.id)
    }
    showSerialMonitor()
  }

  func selectDeviceAndMonitor(_ device: SerialDevice) {
    guard canSelectMonitorPort, devices.contains(device) else { return }
    setSerialPath(device.id)
    requestSerialOpen(for: device)
  }

  func updateSerialSettings(_ mutate: (inout SerialSettings) -> Void) {
    guard canSelectMonitorPort else { return }
    var next = configuration.serial
    mutate(&next)
    guard next != configuration.serial else { return }
    do {
      try next.validate()
    } catch {
      reportError(error.localizedDescription)
      return
    }
    let connectedDevice = serialMonitor.device
    configuration.serial = next
    guard let connectedDevice else { return }
    serialMonitor.close()
    requestSerialOpen(for: connectedDevice)
  }

  private func setPendingAutoReconnect(_ target: SerialDevice?) {
    pendingAutoReconnect = target
    isWaitingSerialReconnect = target != nil
  }

  static func matchingReconnectDevice(
    for previous: SerialDevice, in devices: [SerialDevice]
  ) -> SerialDevice? {
    if let exact = devices.first(where: {
      $0.registryID == previous.registryID && $0.id == previous.id
    }) {
      return exact
    }
    guard let identity = previous.usbIdentity else { return nil }
    let matches = devices.filter { $0.usbIdentity == identity }
    return matches.count == 1 ? matches.first : nil
  }

  private func attemptSerialAutoReconnect() {
    guard autoReconnectSerial, let target = pendingAutoReconnect,
      !serialConnected, !running, canSelectMonitorPort, pausedUARTMonitor == nil
    else { return }
    guard let device = Self.matchingReconnectDevice(for: target, in: devices),
      isSerialPortAvailable(device)
    else { return }
    do {
      try connectSerial(device)
      if serialPath != device.id { serialPath = device.id }
      setPendingAutoReconnect(nil)
      output.appendSerialNotice(
        l10n.tr(
          .init("log.serialReconnected", defaultValue: "Reconnected to \(device.label).")),
        timestamp: currentSerialTimestamp(),
        showTimestamp: showTimestamps)
    } catch let error where Self.canRetrySerialOpen(error) {
      // Device discovery and the availability of its serial node can briefly differ.
    } catch {
      setPendingAutoReconnect(nil)
      reportError(error.localizedDescription)
    }
  }

  func toggleSerial() {
    guard canToggleSerial else { return }
    serialMonitor.cancelDeferredOpen()
    postFlashMonitor = nil
    if isWaitingSerialReconnect {
      setPendingAutoReconnect(nil)
      return
    }
    if serialConnected {
      setPendingAutoReconnect(nil)
      serialMonitor.close()
      return
    }
    guard let device = selectedSerial else {
      reportError(
        l10n.tr(
          .init("error.selectMonitorSerial", defaultValue: "Select a serial port to listen on.")))
      return
    }
    requestSerialOpen(for: device)
  }

  private func requestSerialOpen(for device: SerialDevice) {
    guard canSelectMonitorPort, !serialConnected, selectedSerial == device else { return }
    if case .uart(let target) = activeFlashConnection, target.isSamePort(as: device) { return }
    let reading = chipTask
    if reading != nil || serialMonitor.isClosing(device) {
      reading?.cancel()
      serialMonitor.deferOpen(for: device, waitingFor: reading) { [weak self] in
        self?.requestSerialOpen(for: device)
      }
      return
    }
    do {
      try connectSerial(device)
      setPendingAutoReconnect(nil)
    } catch {
      reportError(error.localizedDescription)
    }
  }

  func setSerialReceiveFormat(_ format: SerialFormat) {
    guard output.serialFormat != format else { return }
    output.serialFormat = format
    saveSerialPreferences()
  }

  func addSerialSnippet(name: String, command: SerialCommand) {
    let trimmedName = name.trimmingCharacters(in: .whitespacesAndNewlines)
    let resolvedName =
      trimmedName.isEmpty
      ? (command.input.isEmpty ? command.lineEnding.rawValue : command.input)
      : trimmedName
    serialSnippets.append(SerialSnippet(name: resolvedName, command: command))
    saveSerialPreferences(snippetsChanged: true)
  }

  func removeSerialSnippet(_ id: UUID) {
    serialSnippets.removeAll { $0.id == id }
    saveSerialPreferences(snippetsChanged: true)
  }

  func loadSerialSnippet(_ snippet: SerialSnippet) {
    serialCommand = snippet.command
  }

  func sendSerialSnippet(_ snippet: SerialSnippet) {
    sendSerial(snippet.command, recordInHistory: false)
  }

  func recallSerialCommand(previous: Bool) {
    serialTransmitByProject[project, default: SerialTransmit()].recall(previous: previous)
  }

  func sendSerialCommand() {
    guard canSendSerial else { return }
    sendSerial(serialCommand, recordInHistory: true)
  }

  private func sendSerial(_ command: SerialCommand, recordInHistory: Bool) {
    guard serialConnected, !sendingSerial else { return }
    let bytes: Data
    do {
      bytes = try command.payload()
    } catch {
      reportError(error.localizedDescription)
      return
    }
    let key = project
    serialMonitor.send(bytes) { [weak self] result, isCurrent in
      guard let self else { return }
      switch result {
      case .success:
        if isCurrent {
          self.output.appendSerialTX(
            text: command.echoText(encodedBytes: bytes),
            hex: SerialCommand.formatHEX(bytes),
            byteCount: bytes.count,
            timestamp: self.currentSerialTimestamp(),
            showTimestamp: self.showTimestamps,
            echo: self.showSerialLocalEcho)
        }
        if recordInHistory {
          self.serialTransmitByProject[key, default: SerialTransmit()].record(command)
        }
      case .failure(let error):
        if isCurrent { self.reportError(error.localizedDescription) }
      }
    }
  }

  // MARK: - Tools, Storage & Trust Settings

  func chooseToolDirectory() {
    guard canStartAction, !loadingCube else { return }
    chooseDirectory(
      title: l10n.tr(
        .init("panel.chooseToolDirectory", defaultValue: "Choose tools installation directory")),
      canCreate: true
    ) { directory in
      self.toolDirectory = directory
      self.preferences.set(directory.path, forKey: "toolDirectory")
      self.invalidateToolchainSelection()
      await self.refreshToolDirectory()
    }
  }

  func resetToolDirectory() {
    guard canStartAction, !loadingCube else { return }
    toolDirectory = CubeInstallation.defaultDirectory
    preferences.removeObject(forKey: "toolDirectory")
    invalidateToolchainSelection()
    Task { await refreshToolDirectory() }
  }

  private func invalidateToolchainSelection() {
    _ = cancelTargetDiscovery()
    targets = []
    toolUpdateTask?.cancel()
    onlineBundles = [:]
    previousBundles = []
    obsoleteBundles = []
    hasCheckedToolUpdates = false
    toolUpdateCheckError = nil
    cubeVersion = nil
    cubeMessageState = nil
    hasCheckedCube = false
    buildBundleRows = CubeCLI.defaultBuildBundles
    programmerBundleRows = CubeCLI.defaultProgrammerBundles
    buildToolsIssue = l10n.tr(.init("tools.checking", defaultValue: "Checking toolchains…"))
    programmerIssue = buildToolsIssue
  }

  private func refreshToolDirectory() async {
    guard !running, case .success = await refreshCube() else { return }
    await toolUpdateTask?.value
    if !hasCheckedToolUpdates { _ = startToolUpdateCheck() }
  }

  private func refreshCube() async -> Result<Void, Error> {
    guard !loadingCube else { return .failure(CancellationError()) }
    let directory = toolDirectory
    loadingCube = true
    defer {
      loadingCube = false
      if targets.isEmpty { scheduleTargetDiscovery() }
      scheduleChipRead()
    }
    var detectedVersion: String?
    do {
      if let cli = try cubeCLI {
        let version = try await cli.version()
        detectedVersion = version
        let tools = try await cli.toolStatus()
        try Task.checkCancellation()
        guard directory == toolDirectory else { return .failure(CancellationError()) }
        cubeVersion = version
        cubeMessageState = nil
        hasCheckedCube = true
        applyToolStatus(tools)
      } else {
        cubeVersion = nil
        cubeMessageState = .notFound
        hasCheckedCube = true
        buildBundleRows = CubeCLI.defaultBuildBundles
        programmerBundleRows = CubeCLI.defaultProgrammerBundles
        previousBundles = []
        obsoleteBundles = []
        toolUpdateTask?.cancel()
        onlineBundles = [:]
        hasCheckedToolUpdates = false
        toolUpdateCheckError = nil
        buildToolsIssue = l10n.tr(
          .init("cube.installInTools", defaultValue: "Install STM32CubeCLI in Toolchains."))
        programmerIssue = buildToolsIssue
      }
    } catch is CancellationError {
      return .failure(CancellationError())
    } catch {
      guard directory == toolDirectory else { return .failure(CancellationError()) }
      cubeVersion = detectedVersion
      cubeMessageState = detectedVersion == nil ? .custom(error.localizedDescription) : nil
      hasCheckedCube = true
      buildBundleRows = CubeCLI.defaultBuildBundles
      programmerBundleRows = CubeCLI.defaultProgrammerBundles
      previousBundles = []
      obsoleteBundles = []
      buildToolsIssue = error.localizedDescription
      programmerIssue = error.localizedDescription
      return .failure(error)
    }
    return .success(())
  }

  private func startToolUpdateCheck() -> Task<Void, Never>? {
    guard !Task.isCancelled, !loadingCube, !isManagingTools, cubeVersion != nil
    else { return nil }
    if let toolUpdateTask { return toolUpdateTask }
    toolUpdateCheckError = nil
    let task = Task { [weak self] in
      guard let self else { return }
      defer { toolUpdateTask = nil }
      do {
        try Task.checkCancellation()
        let online = try await requireCube().latestOnlineBundles()
        try Task.checkCancellation()
        onlineBundles = online
        hasCheckedToolUpdates = true
      } catch is CancellationError {
        return
      } catch {
        if !Task.isCancelled { toolUpdateCheckError = error.localizedDescription }
      }
    }
    toolUpdateTask = task
    return task
  }

  func checkToolUpdates() async {
    await startToolUpdateCheck()?.value
  }

  func refreshTools() async {
    guard canStartAction, !loadingCube else { return }
    statusState = .verifyingTools
    let local = await refreshCube()
    if statusState == .verifyingTools {
      switch local {
      case .success:
        statusState =
          if missingRequiredToolCount > 0 {
            .unavailableTools(missingRequiredToolCount)
          } else if buildToolsIssue != nil || programmerIssue != nil { .failed } else {
            .toolsReady
          }
      case .failure(is CancellationError): statusState = .cancelled
      case .failure: statusState = .failed
      }
    }
    if case .success = local { await checkToolUpdates() }
  }

  private func applyToolStatus(_ tools: CubeToolStatus) {
    buildBundleRows = tools.buildBundles
    programmerBundleRows = tools.programmerBundles
    previousBundles = tools.previousBundles
    obsoleteBundles = tools.obsoleteBundles
    buildToolsIssue = tools.buildIssue
    programmerIssue = tools.programmerIssue
  }

  private func logInterruptedToolUpdate(_ targets: [CubeOnlineBundle], log: ToolLog) {
    let installed = targets.filter { target in
      bundleRows.contains { $0.name == target.name && $0.version == target.version && $0.installed }
    }
    if !installed.isEmpty {
      let versions = installed.map { "\(toolName($0.name)) \($0.version)" }.joined(separator: ", ")
      log(
        l10n.tr(
          .init(
            "tools.log.installedTargets", defaultValue: "Installed target versions: \(versions)."))
          + "\n")
    }
    let remaining = targets.filter { !installed.contains($0) }
    if !remaining.isEmpty {
      let versions = remaining.map { "\(toolName($0.name)) \($0.version)" }.joined(separator: ", ")
      log(
        l10n.tr(.init("tools.log.remainingTargets", defaultValue: "Still to install: \(versions)."))
          + "\n")
    }
  }

  func revealInFinder(_ url: URL) {
    if FileManager.default.fileExists(atPath: url.path) {
      NSWorkspace.shared.activateFileViewerSelecting([url])
    } else {
      NSWorkspace.shared.open(url.deletingLastPathComponent())
    }
  }

  func resolveSourceLocation(_ location: BuildDiagnosticLocation) -> URL? {
    location.resolveURL(relativeTo: project)
  }

  func openSourceLocation(_ location: BuildDiagnosticLocation) {
    guard let fileURL = resolveSourceLocation(location) else { return }

    if let scheme = externalEditor.urlScheme {
      var components = URLComponents()
      components.scheme = scheme
      components.host = "file"
      let suffix = location.column.map { ":\(location.line):\($0)" } ?? ":\(location.line)"
      components.path = fileURL.path + suffix
      if let editorURL = components.url,
        NSWorkspace.shared.urlForApplication(toOpen: editorURL) != nil,
        NSWorkspace.shared.open(editorURL)
      {
        return
      }
    } else if externalEditor == .xcode {
      openWithXcode(fileURL, line: location.line)
      return
    }

    openSourceFileWithDefaultEditor(fileURL)
  }

  private func openSourceFileWithDefaultEditor(_ fileURL: URL) {
    let resolved = fileURL.resolvingSymlinksInPath()
    do {
      let values = try resolved.resourceValues(forKeys: [.contentTypeKey, .isExecutableKey])
      let type = values.contentType
      // Keep executable scripts and other launchable files in a text editor.
      if type?.conforms(to: .plainText) == true,
        type?.conforms(to: .shellScript) == false,
        values.isExecutable == false
      {
        openWithDefaultApplication(resolved)
      } else if let editor = NSWorkspace.shared.urlForApplication(
        withBundleIdentifier: "com.apple.TextEdit")
      {
        openItem(resolved, withApplicationAt: editor)
      }
    } catch {
      reportError(error.localizedDescription)
    }
  }

  func revealSourceLocation(_ location: BuildDiagnosticLocation) {
    guard let fileURL = resolveSourceLocation(location) else { return }
    revealInFinder(fileURL)
  }

  func revealCubeDirectory() {
    revealInFinder(toolDirectory)
  }

  func revealBuildCache() {
    revealInFinder(CMakeBuild.defaultCache)
  }

  func measureBuildCacheBytes() async throws -> Int64 {
    let cacheURL = CMakeBuild.defaultCache
    let scan = Task.detached(priority: .utility) {
      try Self.directorySize(at: cacheURL)
    }
    return try await withTaskCancellationHandler {
      try await scan.value
    } onCancel: {
      scan.cancel()
    }
  }

  private nonisolated static func directorySize(at url: URL) throws -> Int64 {
    let failure = CocoaError(.fileReadUnknown, userInfo: [NSURLErrorKey: url])
    do {
      guard try url.resourceValues(forKeys: [.isDirectoryKey]).isDirectory == true else {
        throw failure
      }
    } catch let error as CocoaError where error.code == .fileReadNoSuchFile {
      return 0
    }
    let keys: Set<URLResourceKey> = [.isRegularFileKey, .totalFileAllocatedSizeKey, .fileSizeKey]
    var scanError: (any Error)?
    guard
      let enumerator = FileManager.default.enumerator(
        at: url, includingPropertiesForKeys: Array(keys),
        errorHandler: { _, error in
          scanError = error
          return false
        })
    else { throw failure }
    var total: Int64 = 0
    for case let fileURL as URL in enumerator {
      try Task.checkCancellation()
      let values = try fileURL.resourceValues(forKeys: keys)
      guard values.isRegularFile == true else { continue }
      guard let bytes = values.totalFileAllocatedSize ?? values.fileSize else { throw failure }
      total += Int64(bytes)
    }
    if let scanError { throw scanError }
    try Task.checkCancellation()
    return total
  }

  func clearBuildCache() async {
    guard canStartAction else { return }
    let discovery = cancelTargetDiscovery()
    running = true
    defer {
      running = false
      refreshDevices()
    }
    await discovery?.value
    do {
      try await Task.detached(priority: .userInitiated) {
        do {
          try FileManager.default.removeItem(at: CMakeBuild.defaultCache)
        } catch let error as CocoaError where error.code == .fileNoSuchFile {
          return
        }
      }.value
      receive(.clearArtifact)
      flashNotice(l10n.tr(.init("notice.clearedBuildCache", defaultValue: "Build cache cleared")))
    } catch {
      reportError(error.localizedDescription)
    }
  }

  // MARK: - Finder, Copy & Export

  func revealProject(_ customURL: URL? = nil) {
    if let target = customURL ?? project {
      NSWorkspace.shared.activateFileViewerSelecting([target])
    }
  }

  private func clearArtifactDetails() {
    artifactReadID = UUID()
    firmwareByteCount = nil
    firmwareFlashBytes = nil
    firmwareRAMBytes = nil
    firmwareFlashDelta = nil
    firmwareRAMDelta = nil
    firmwareSections = []
    firmwareRanges = []
  }

  private func refreshArtifactDetails(
    _ file: URL, address: UInt64?, trackBuildDelta: Bool = false
  ) {
    clearArtifactDetails()
    let token = artifactReadID
    let deltaKey =
      trackBuildDelta
      ? project.map { "\($0.path)::\(configuration.cmake.target ?? file.lastPathComponent)" } : nil
    Task { [weak self] in
      let result = await Task.detached(priority: .userInitiated) {
        try FirmwareImage(file: file, binaryAddress: address)
      }.result
      guard let self, self.artifactReadID == token, self.lastArtifact == file else { return }
      let image: FirmwareImage
      switch result {
      case .success(let value): image = value
      case .failure(let error):
        guard !(error is CancellationError) else { return }
        self.reportError(error.localizedDescription)
        return
      }
      self.firmwareByteCount = image.byteCount
      self.firmwareFlashBytes = image.internalFlashBytes
      self.firmwareRAMBytes = image.staticRAMBytes
      self.firmwareSections = image.sections ?? []
      self.firmwareRanges = image.ranges
      if let deltaKey {
        let currentFlash = image.internalFlashBytes ?? image.byteCount
        let currentRAM = image.staticRAMBytes
        if let previous = self.previousProjectBuildSizes[deltaKey] {
          if let prevFlash = previous.flash {
            self.firmwareFlashDelta = currentFlash - prevFlash
          }
          if let currentRAM, let prevRAM = previous.ram {
            self.firmwareRAMDelta = currentRAM - prevRAM
          }
        }
        self.previousProjectBuildSizes[deltaKey] = (currentFlash, currentRAM)
      }
    }
  }

  func exportArtifact(as format: FirmwareExportFormat) {
    guard canExportArtifact, let artifact = lastArtifact else { return }
    let binaryAddress = standaloneImage?.file == artifact ? standaloneImage?.address : nil
    let stem = artifact.deletingPathExtension().lastPathComponent
    let ext = format == .hex ? "hex" : "bin"
    let dialog = NSSavePanel()
    dialog.allowedContentTypes = [format == .hex ? .firmwareHEX : .firmwareBIN]
    dialog.nameFieldStringValue = "\(stem).\(ext)"
    chooseFile(using: dialog) { destination in
      do {
        let baseAddress: UInt64? = try await Task.detached(priority: .userInitiated) {
          let image = try FirmwareImage(file: artifact, binaryAddress: binaryAddress)
          switch format {
          case .hex:
            try image.intelHEX().write(to: destination, options: .atomic)
            return nil
          case .bin:
            let binary = try image.flatBinary()
            try binary.data.write(to: destination, options: .atomic)
            return binary.baseAddress
          }
        }.value
        if let baseAddress {
          let hex = String(baseAddress, radix: 16, uppercase: true)
          let addrText = "0x" + String(repeating: "0", count: max(0, 8 - hex.count)) + hex
          self.flashNotice(
            self.l10n.tr(
              .init(
                "notice.exportedBinary",
                defaultValue: "Exported \(destination.lastPathComponent) (\(addrText))")))
        } else {
          self.flashNotice(
            self.l10n.tr(
              .init(
                "notice.exportedFile", defaultValue: "Exported \(destination.lastPathComponent)")))
        }
      } catch {
        self.reportError(error.localizedDescription)
      }
    }
  }

  func formatSignedBytesDelta(_ delta: Int) -> String {
    let prefix = delta > 0 ? "+" : (delta < 0 ? "−" : "")
    return prefix + formatBytes(abs(delta))
  }

  func revealArtifact() {
    if let lastArtifact { NSWorkspace.shared.activateFileViewerSelecting([lastArtifact]) }
  }

  func clearActiveConsole() {
    guard canClearActiveConsole else { return }
    switch activePane {
    case .buildLog: output.clearLog()
    case .serial: output.clearSerial()
    case .terminal: terminalSession?.clearScrollback()
    }
  }

  func copyText(_ text: String, label: String? = nil) {
    let pasteboard = NSPasteboard.general
    pasteboard.clearContents()
    pasteboard.setString(text, forType: .string)
    flashNotice(
      label ?? l10n.tr(.init("notice.copiedClipboard", defaultValue: "Copied to clipboard")))
  }

  func exportConsole(isSerial: Bool) {
    if isSerial {
      flushPendingSerial()
    } else {
      output.flushLog()
    }
    let dialog = NSSavePanel()
    dialog.nameFieldStringValue = isSerial ? "tekmor-serial.log" : "tekmor-build.log"
    let content = isSerial ? output.transcript : output.log
    chooseFile(using: dialog) { url in
      do {
        try content.write(to: url, atomically: true, encoding: .utf8)
        self.flashNotice(
          self.l10n.tr(
            .init("notice.exportedFile", defaultValue: "Exported \(url.lastPathComponent)")))
      } catch {
        self.reportError(error.localizedDescription)
      }
    }
  }

  // MARK: - Internal Execution

  private func perform(
    _ action: Action, context: STM32Workflow.Context, token: UUID
  ) async throws {
    switch action {
    case .installCube, .installBundle, .prepareAllTools, .updateBundles, .restoreBundle,
      .cleanObsoleteBundles:
      let log = toolLogger(token: token)
      let change: Result<WorkspaceStatus, Error>
      do {
        let completion: WorkspaceStatus
        switch action {
        case .installCube:
          statusState = .installingTool("STM32CubeCLI")
          try await CubeInstallation(directory: toolDirectory).install(log: log)
          completion = .custom(
            l10n.tr(.init("status.cubeInstalled", defaultValue: "CubeCLI installed")))
        case .installBundle(let name):
          statusState = .installingTool(toolName(name))
          try await requireCube().installBundle(name, log: log)
          completion = .toolInstalled(toolName(name))
        case .prepareAllTools:
          if try cubeCLI == nil {
            statusState = .installingTool("STM32CubeCLI")
            try await CubeInstallation(directory: toolDirectory).install(log: log)
          }
          statusState = .preparing
          try await requireCube().prepareAllTools(log: log)
          completion = .toolsReady
        case .updateBundles(let targets):
          let cli = try requireCube()
          for (index, target) in targets.enumerated() {
            try Task.checkCancellation()
            let name = toolName(target.name)
            toolActivity = .updatingBundle(target.name)
            statusState =
              targets.count == 1
              ? .updatingTool(name)
              : .updatingToolProgress(name, current: index + 1, total: targets.count)
            try await cli.updateBundle(target.name, targetVersion: target.version, log: log)
          }
          completion =
            if targets.count == 1, let target = targets.first {
              .toolUpdated(toolName(target.name))
            } else { .toolsUpdated }
        case .restoreBundle(let previous, let current):
          let name = toolName(previous.name)
          statusState = .restoringTool(name)
          try await requireCube().restorePreviousBundle(previous, replacing: current, log: log)
          completion = .toolRestored(name, version: previous.version)
        case .cleanObsoleteBundles(let bundles):
          statusState = .cleaningOldTools
          try await requireCube().removeObsoleteBundles(bundles, log: log)
          completion = .oldToolsCleaned
        default:
          return
        }
        try Task.checkCancellation()
        change = .success(completion)
      } catch {
        change = .failure(error)
      }

      // Reconcile disk state even when the mutation task was cancelled. Actions stay gated until the scan finishes.
      statusState = .verifyingTools
      let local = await Task { await refreshCube() }.value
      switch change {
      case .success(let completion):
        try local.get()
        statusState = completion
      case .failure(let error):
        switch local {
        case .success:
          if case .updateBundles(let targets) = action {
            logInterruptedToolUpdate(targets, log: log)
          }
        case .failure(let refreshError):
          log(
            l10n.tr(
              .init(
                "tools.log.refreshFailed",
                defaultValue:
                  "Could not read installed component versions: \(refreshError.localizedDescription)"
              )) + "\n")
        }
        throw error
      }
    case .flash(let file, let address, let standalone):
      try await performWorkflow(
        .flash(file, address: address, standalone: standalone), context: context,
        token: token)
    case .inspect:
      try await performWorkflow(.inspect, context: context, token: token)
    case .reconfigure:
      try await performWorkflow(.reconfigure, context: context, token: token)
    case .cleanProjectCache:
      guard let project else { return }
      if standaloneImage == nil { receive(.clearArtifact) }
      let cleanup = Task.detached(priority: .userInitiated) {
        try CMakeBuild().cleanCache(for: project)
      }
      try await withTaskCancellationHandler {
        try await cleanup.value
      } onCancel: {
        cleanup.cancel()
      }
      statusState = .projectCacheCleared
    case .resetTarget:
      try await performWorkflow(.resetTarget, context: context, token: token)
    case .eraseFlash:
      try await performWorkflow(.eraseFlash, context: context, token: token)
    case .dumpFlash(let destination):
      try await withRestoredUARTMonitor {
        try await performWorkflow(.dumpFlash(destination), context: context, token: token)
      }
    case .build:
      try await performWorkflow(.build, context: context, token: token)
    case .run:
      try await performWorkflow(.run, context: context, token: token)
    }
  }

  private func performWorkflow(
    _ action: STM32Workflow.Action, context: STM32Workflow.Context, token: UUID
  ) async throws {
    let outcome = try await workflow.execute(
      action, context: context, interaction: self, log: logger(token: token))
    switch outcome {
    case .inspected(let count):
      statusState = .loadedTargets(count)
    case .awaitingTarget:
      statusState = .selectTarget
      return
    case .built(let artifact):
      statusState = .buildComplete(artifact.lastPathComponent)
    case .flashed:
      switch activeFlashConnection {
      case .uart, .dfu:
        statusState = uartApplicationStarted ? .verifiedAndStarted : .verifiedNeedsReset
      case .swd, nil:
        statusState = .verifiedAndReset
      }
      if autoMonitorAfterFlash {
        schedulePostFlashMonitor(resuming: pausedUARTMonitor?.device)
      } else if let pausedUARTMonitor {
        resumeUARTMonitor(pausedUARTMonitor)
        if serialConnected { revealConsoleOutput(.serial) }
      }
    case .targetReset:
      statusState = .targetReset
    case .flashErased:
      statusState = .flashErased
    case .flashDumped(let file, _):
      statusState = .flashDumped(file.lastPathComponent)
      flashNotice(
        l10n.tr(.init("notice.exportedFile", defaultValue: "Exported \(file.lastPathComponent)")))
    }
  }

  func schedulePostFlashMonitor(resuming device: SerialDevice?) {
    guard autoMonitorAfterFlash else { return }
    postFlashMonitorRetry?.cancel()
    postFlashMonitor = (
      device.map(PostFlashPort.previousDevice) ?? .selected, .now + .seconds(10)
    )
    attemptPostFlashMonitor()
    guard postFlashMonitor != nil else { return }
    postFlashMonitorRetry = Task { [weak self] in
      while !Task.isCancelled {
        do {
          try await Task.sleep(for: .milliseconds(500))
        } catch {
          return
        }
        guard let self, !Task.isCancelled else { return }
        self.refreshDevices()
      }
    }
  }

  private func attemptPostFlashMonitor() {
    guard let request = postFlashMonitor else { return }
    guard request.expires > .now else {
      postFlashMonitor = nil
      return
    }
    guard !running, canSelectMonitorPort, pendingAutoReconnect == nil else { return }
    if serialConnected {
      postFlashMonitor = nil
      revealConsoleOutput(.serial)
      return
    }
    let candidate: SerialDevice?
    switch request.port {
    case .selected:
      candidate = selectedSerial
    case .previousDevice(let device):
      candidate = Self.matchingReconnectDevice(for: device, in: devices)
    }
    guard let device = candidate, isSerialPortAvailable(device) else { return }
    do {
      try connectSerial(device)
      if serialPath != device.id { serialPath = device.id }
      postFlashMonitor = nil
      revealConsoleOutput(.serial)
    } catch let error where Self.canRetrySerialOpen(error) {
      // Retry after the driver finishes reenumerating the port.
    } catch {
      postFlashMonitor = nil
      reportError(error.localizedDescription, logDestination: .build)
    }
  }

  private func isSerialPortAvailable(_ device: SerialDevice) -> Bool {
    if case .uart(let active) = activeFlashConnection, active.isSamePort(as: device) {
      return false
    }
    if case .uart(let active) = activeChipConnection, active.isSamePort(as: device) {
      return false
    }
    return !serialMonitor.isClosing(device)
  }

  private static func canRetrySerialOpen(_ error: any Error) -> Bool {
    let failure = error as NSError
    guard failure.domain == NSPOSIXErrorDomain else { return false }
    switch failure.code {
    case Int(EBUSY), Int(ENODEV), Int(ENOENT), Int(ENXIO): return true
    default: return false
    }
  }

  private func resumeUARTMonitor(_ paused: SerialMonitor?) {
    guard let paused else { return }
    refreshDevices(autoSelect: false)
    guard let selected = selectedSerial,
      selected == paused.device, !serialConnected, configuration.serial == paused.settings
    else { return }
    do {
      try connectSerial(selected)
      setPendingAutoReconnect(nil)
    } catch {
      reportError(error.localizedDescription, logDestination: .build)
    }
  }

  private func connectSerial(_ device: SerialDevice) throws {
    try serialMonitor.open(device, settings: configuration.serial) { [weak self] event in
      self?.receiveSerialEvent(event)
    }
  }

  private func receiveSerialEvent(_ event: SerialMonitorSession.Event) {
    switch event {
    case .opened(let inbox):
      output.serialInbox = inbox
    case .received:
      flushPendingSerial(scheduled: true)
    case .closed:
      flushPendingSerial()
      output.finishSerialStream()
      output.serialInbox = SerialInbox()
    case .disconnected(let device, let message):
      if autoReconnectSerial {
        setPendingAutoReconnect(device)
        output.appendSerialNotice(
          l10n.tr(
            .init(
              "log.serialReconnectingHint",
              defaultValue: "\(message) Waiting to reconnect…")),
          timestamp: currentSerialTimestamp(), showTimestamp: showTimestamps)
      } else {
        output.appendSerialNotice(
          l10n.tr(
            .init(
              "log.serialDisconnectedHint",
              defaultValue: "\(message) Reconnect it to resume listening.")),
          timestamp: currentSerialTimestamp(), showTimestamp: showTimestamps)
      }
      refreshDevices()
    }
  }

  private func requireCube() throws -> CubeCLI {
    guard let cli = try cubeCLI else {
      throw TekmorError(
        l10n.tr(.init("cube.installInTools", defaultValue: "Install STM32CubeCLI in Toolchains.")))
    }
    return cli
  }

  private func reportError(_ message: String, logDestination: LogDestination? = nil) {
    errorLogDestination = logDestination
    errorMessage = message
  }

  private func logger(token: UUID) -> ToolLog {
    let inbox = output.logInbox
    return { [weak self] text in
      guard inbox.append(text) else { return }
      DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(33)) { [weak self] in
        guard let self, self.operationID == token, self.output.logInbox === inbox else { return }
        self.output.flushLog(scheduled: true)
      }
    }
  }

  private func toolLogger(token: UUID) -> ToolLog {
    let inbox = output.toolLogInbox
    return { [weak self] text in
      guard inbox.append(text) else { return }
      DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(33)) { [weak self] in
        guard let self, self.operationID == token, self.output.toolLogInbox === inbox else {
          return
        }
        self.output.flushToolLog(scheduled: true)
      }
    }
  }

  private func defaultConfiguration() -> ProjectConfiguration {
    var defaults = ProjectConfiguration()
    defaults.flash = defaultFlashMethod
    defaults.serial.baud = defaultBaudRate
    return defaults
  }

  private func saveSerialSelection(_ path: String?, key: String) {
    guard !restoringProjectPreferences else { return }
    if project != nil {
      saveProjectPreferences()
    } else {
      preferences.set(path, forKey: key)
    }
  }

  private func saveSerialPreferences(snippetsChanged: Bool = false) {
    guard !restoringProjectPreferences else { return }
    if project != nil {
      saveProjectPreferences()
    } else {
      preferences.set(output.serialFormat.rawValue, forKey: "serialReceiveFormat")
      preferences.set(serialCommand.format.rawValue, forKey: "serialSendFormat")
      preferences.set(serialCommand.lineEnding.rawValue, forKey: "serialLineEnding")
      if snippetsChanged {
        do {
          preferences.set(
            try JSONEncoder().encode(serialSnippets), forKey: "standaloneSerialSnippets")
        } catch {
          reportError(error.localizedDescription)
        }
      }
    }
  }

  private func restoreStandaloneSerialPreferences() {
    let receiveFormat =
      preferences.string(forKey: "serialReceiveFormat").flatMap(SerialFormat.init(rawValue:))
      ?? .text
    let sendFormat =
      preferences.string(forKey: "serialSendFormat").flatMap(SerialFormat.init(rawValue:)) ?? .text
    let lineEnding =
      preferences.string(forKey: "serialLineEnding").flatMap(SerialLineEnding.init(rawValue:))
      ?? .none
    var snippets: [SerialSnippet] = []
    if let saved = preferences.object(forKey: "standaloneSerialSnippets") {
      do {
        guard let data = saved as? Data else { throw CocoaError(.coderInvalidValue) }
        snippets = try JSONDecoder().decode([SerialSnippet].self, from: data)
      } catch {
        reportError(error.localizedDescription)
      }
    }
    applyRestoredSerialPreferences(
      receiveFormat: receiveFormat, sendFormat: sendFormat, lineEnding: lineEnding,
      snippets: snippets)
  }

  private func applyRestoredSerialPreferences(
    receiveFormat: SerialFormat, sendFormat: SerialFormat, lineEnding: SerialLineEnding,
    snippets: [SerialSnippet]
  ) {
    output.serialFormat = receiveFormat
    var transmit = serialTransmitByProject[project] ?? SerialTransmit()
    transmit.command.format = sendFormat
    transmit.command.lineEnding = lineEnding
    serialTransmitByProject[project] = transmit
    serialSnippets = snippets
  }

  private func saveProjectPreferences() {
    guard !restoringProjectPreferences, let project else { return }
    do {
      try ProjectPreferences(
        configuration: configuration,
        monitorPort: serialPath,
        flashPort: flashSerialPath,
        dfuSerialNumber: preferredDFUSerialNumber,
        receiveFormat: output.serialFormat,
        sendFormat: serialCommand.format,
        lineEnding: serialCommand.lineEnding,
        snippets: serialSnippets
      ).save(for: project.path, in: preferences)
    } catch {
      reportError(error.localizedDescription)
    }
  }

  private func cancelTargetDiscovery() -> Task<Void, Never>? {
    targetDiscoveryID = UUID()
    targetDiscovery?.cancel()
    discoveringTargets = false
    return targetDiscovery
  }

  private func scheduleTargetDiscovery(chooseDefaultPreset: Bool = true) {
    guard let project else { return }
    let previous = cancelTargetDiscovery()
    guard !loadingCube, !running, buildToolsIssue == nil else { return }
    let token = targetDiscoveryID
    let options = configuration.cmake
    discoveringTargets = true
    targetDiscovery = Task { [weak self] in
      guard let self else { return }
      defer {
        if targetDiscoveryID == token {
          targetDiscovery = nil
          discoveringTargets = false
        }
      }
      await previous?.value
      do {
        try Task.checkCancellation()
        let cli = try requireCube()
        let builder = CMakeBuild()
        let presets = CMakeBuild.selectPreset(
          from: try await builder.presets(in: project, cli: cli), options: options,
          chooseDefault: chooseDefaultPreset)
        var current = options
        current.configurePreset = presets.selected
        guard targetDiscoveryID == token else { return }
        self.presets = presets.names
        configuration.cmake.configurePreset = presets.selected
        try current.validateConfigurePreset(in: presets.names)
        guard current.configurePreset != nil || current.toolchainFile != nil else {
          receive(.targets([], selected: nil))
          return
        }
        let selection = try await builder.configure(
          project: project, options: current, cli: cli, preferCached: true)
        guard targetDiscoveryID == token, !Task.isCancelled else { return }
        let selected = CMakeBuild.selectTarget(
          configuration.cmake.target, from: selection.targets, replaceMissing: true)
        receive(.targets(selection.targets, selected: selected))
      } catch is CancellationError {
      } catch {
        guard targetDiscoveryID == token else { return }
        // An unsuccessful configure cannot tell whether the saved target still exists.
        targets = []
        reportError(error.localizedDescription, logDestination: .build)
      }
    }
  }

  private func proposedPresets(in project: URL) throws -> [String] {
    struct File: Decodable {
      struct Entry: Decodable {
        let name: String
        let hidden: Bool?
      }
      let configurePresets: [Entry]?
    }
    let names = try ["CMakePresets.json", "CMakeUserPresets.json"].flatMap { filename -> [String] in
      let data: Data
      do {
        data = try Data(contentsOf: project.appendingPathComponent(filename))
      } catch let error as CocoaError where error.code == .fileReadNoSuchFile {
        return []
      }
      let parsed = try JSONDecoder().decode(File.self, from: data)
      return (parsed.configurePresets ?? []).filter { $0.hidden != true }.map(\.name)
    }
    return CMakeBuild.sortedPresets(names)
  }

  private func flashNotice(_ message: String) {
    noticeTask?.cancel()
    copiedNotice = message
    AccessibilityNotification.Announcement(message).post()
    noticeTask = Task { [weak self] in
      try? await Task.sleep(for: .seconds(2.0))
      guard !Task.isCancelled else { return }
      self?.copiedNotice = nil
    }
  }

  // MARK: - Console Output

  private func currentSerialTimestamp() -> String {
    Date.now.formatted(.dateTime.hour().minute().second().locale(locale))
  }

  private func flushPendingSerial(scheduled: Bool = false) {
    _ = output.flushSerial(
      scheduled: scheduled,
      timestamp: currentSerialTimestamp(),
      showTimestamp: showTimestamps
    )
  }

  // MARK: - Formatting Helpers

  func formatBytes(_ bytes: Int) -> String {
    formatBytes64(Int64(bytes))
  }

  func formatBytes64(_ bytes: Int64) -> String {
    if bytes >= 1024 * 1024 {
      let value = Double(bytes) / (1024.0 * 1024.0)
      return "\(value.formatted(.number.precision(.fractionLength(1)).locale(locale))) MiB"
    }
    if bytes >= 1024 {
      let value = Double(bytes) / 1024.0
      return "\(value.formatted(.number.precision(.fractionLength(1)).locale(locale))) KiB"
    }
    return "\(bytes.formatted(.number.locale(locale))) B"
  }

  // MARK: - File Panels

  func chooseDirectory(
    title: String, canCreate: Bool = false, onSelection: @escaping @MainActor (URL) async -> Void
  ) {
    let panel = NSOpenPanel()
    panel.canChooseDirectories = true
    panel.canChooseFiles = false
    panel.canCreateDirectories = canCreate
    panel.message = title
    chooseFile(using: panel, onSelection: onSelection)
  }

  private func chooseFile(
    using panel: NSSavePanel, onSelection: @escaping @MainActor (URL) async -> Void
  ) {
    guard !choosingFile else { return }
    choosingFile = true
    Task {
      let response: NSApplication.ModalResponse
      if let window = NSApp.keyWindow, window.sheetParent == nil, window.attachedSheet == nil {
        response = await panel.beginSheetModal(for: window)
      } else {
        // A file panel opened from an existing SwiftUI sheet must not queue behind it.
        response = await panel.begin()
      }
      panel.orderOut(nil)
      choosingFile = false
      if response == .OK, let url = panel.url { await onSelection(url) }
    }
  }
}

extension Workspace: STM32Workflow.Interaction {
  func selectFlashConnection(for method: FlashMethod) throws -> (
    connection: ChipConnection, probeCount: Int
  ) {
    refreshDevices(autoSelect: false)
    if let issue = flashSelectionIssue { throw TekmorError(issue) }
    guard let connection = currentTarget, method == configuration.flash else {
      throw TekmorError(changedTargetMessage)
    }
    return (connection, probes.count)
  }

  func validateFlashConnection(_ connection: ChipConnection, for method: FlashMethod) throws {
    refreshDevices(autoSelect: false)
    guard configuration.flash == method, currentTarget == connection else {
      throw TekmorError(changedTargetMessage)
    }
  }

  func prepareProgrammerConnection(_ connection: ChipConnection) async throws {
    activeFlashConnection = connection
    try await suspendUARTMonitor(for: connection)
  }

  func checkTools(build: Bool, programmer: Bool) async throws {
    let tools = try await requireCube().toolStatus()
    try Task.checkCancellation()
    applyToolStatus(tools)
    if build, let issue = tools.buildIssue { throw TekmorError(issue) }
    if programmer, let issue = tools.programmerIssue { throw TekmorError(issue) }
  }

  func receive(_ event: STM32Workflow.Event) {
    switch event {
    case .clearArtifact:
      lastArtifact = nil
      clearArtifactDetails()
      lastFirmwareUsage = nil
      standaloneImage = nil
    case .toolsReady:
      break
    case .stage(let stage):
      updateStage(stage)
    case .presets(let names, let selected):
      presets = names
      configuration.cmake.configurePreset = selected
    case .targets(let names, let selected):
      targets = names
      configuration.cmake.target = selected
    case .builtArtifact(let artifact, let usage):
      lastArtifact = artifact
      refreshArtifactDetails(artifact, address: nil, trackBuildDelta: true)
      standaloneImage = nil
      lastFirmwareUsage = usage
    case .selectedImage(let file, let address, let standalone):
      lastArtifact = file
      refreshArtifactDetails(file, address: address)
      standaloneImage = standalone ? (file, address) : nil
      lastFirmwareUsage = nil
    case .chipRead(let connection, let info):
      chipHintKeys.removeValue(forKey: connection.id)
      chipReadings[connection.id] = .ready(info)
    case .firmwareUsage(let usage):
      lastFirmwareUsage = usage
    case .writeEnded:
      writing = false
    case .applicationStarted:
      uartApplicationStarted = true
    case .flashProgress:
      break
    }
  }

  private func updateStage(_ stage: STM32Workflow.Stage) {
    switch stage {
    case .listingPresets, .configuring:
      statusState = .configuringCMake
    case .building(let target):
      statusState = .building(target)
    case .checkingFirmware:
      statusState = .checkingFirmware
    case .readingChip:
      statusState = .readingChip
    case .readingFlash:
      statusState = .readingFlash
    case .writing:
      writing = true
      statusState = .writingAndVerifying
    case .resetting:
      statusState = .verifiedResetting
      // When possible, listen through the reset to capture the first bytes from the application.
      if autoMonitorAfterFlash, pendingAutoReconnect == nil, !serialConnected,
        let device = selectedSerial, isSerialPortAvailable(device)
      {
        do {
          try connectSerial(device)
        } catch {
          output.appendSerialNotice(
            error.localizedDescription, timestamp: currentSerialTimestamp(),
            showTimestamp: showTimestamps)
        }
      }
    case .startingApplication:
      statusState = .startingApplication
    case .resettingTarget:
      statusState = .resettingTarget
    case .erasing:
      writing = true
      statusState = .erasingFlash
    }
  }
}

extension UTType {
  fileprivate static var firmwareELF: UTType {
    UTType("com.tekmor.firmware.elf") ?? UTType(filenameExtension: "elf") ?? .data
  }

  fileprivate static var firmwareHEX: UTType {
    UTType("com.tekmor.firmware.hex") ?? UTType(filenameExtension: "hex") ?? .plainText
  }

  fileprivate static var firmwareBIN: UTType {
    UTType("com.tekmor.firmware.bin") ?? UTType(filenameExtension: "bin") ?? .data
  }

  fileprivate static var firmwareOpenTypes: [UTType] {
    var types: [UTType] = [.firmwareELF, .firmwareHEX, .firmwareBIN]
    for ext in ["elf", "axf", "out", "hex", "bin"] {
      if let resolved = UTType(filenameExtension: ext), !types.contains(resolved) {
        types.append(resolved)
      }
    }
    return types
  }
}
