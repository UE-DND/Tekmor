import AppKit
import Observation
import SwiftUI
import TekmorCore
import TekmorWorkbench
import UniformTypeIdentifiers

protocol WorkspaceSerialConnection: Sendable {
  var device: SerialDevice { get }
  func send(_ bytes: Data) async throws
  func close() async
}

extension SerialConnection: WorkspaceSerialConnection {}

@MainActor @Observable
final class Workspace {
  typealias SerialConnector =
    (SerialDevice, SerialSettings, @escaping @Sendable (Data) -> Void, @escaping ToolLog)
    throws -> any WorkspaceSerialConnection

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

    var isToolAction: Bool {
      switch self {
      case .installCube, .installBundle, .prepareAllTools: true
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

  struct OptionBytesSession: Identifiable {
    let id = UUID()
    let connection: ChipConnection
    var loading: Bool = true
    var result: Result<OptionBytesInfo, TekmorError>?
  }

  struct HardwareConfirmation: Identifiable {
    enum Action {
      case flash(URL)
      case erase
    }
    let id: UUID
    let action: Action
    let connection: ChipConnection?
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
    var id: String { path }
    var url: URL { URL(filePath: path, directoryHint: .isDirectory) }
    var name: String { url.lastPathComponent }
    var existsOnDisk: Bool { FileManager.default.fileExists(atPath: path) }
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
      case .toolsReady: l10n.tr(.init("status.toolsReady", defaultValue: "Tools ready"))
      case .verifyingTools:
        l10n.tr(.init("status.verifyingTools", defaultValue: "Checking Cube tools"))
      case .unavailableTools(let count):
        l10n.tr(.init("status.unavailableTools", defaultValue: "Tools to install (\(count))"))
      case .installingTool(let name):
        l10n.tr(.init("status.installingTool", defaultValue: "Installing \(name)"))
      case .toolInstalled(let name):
        l10n.tr(.init("status.toolInstalled", defaultValue: "Installed \(name)"))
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
        l10n.tr(.init("status.flashingUART", defaultValue: "Flashing & verifying via UART"))
      case .flashingSWD:
        l10n.tr(.init("status.flashingSWD", defaultValue: "Flashing & verifying via SWD"))
      case .verifiedNeedsReset:
        l10n.tr(
          .init(
            "status.verifiedNeedsReset", defaultValue: "Flashed & verified · manual reset required")
        )
      case .verifiedAndReset:
        l10n.tr(.init("status.verifiedAndReset", defaultValue: "Flashed, verified & reset"))
      case .startingApplication:
        l10n.tr(.init("status.startingApplication", defaultValue: "Starting the UART application"))
      case .verifiedAndStarted:
        l10n.tr(.init("status.verifiedAndStarted", defaultValue: "Flashed, verified & started"))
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
      if workbench != oldValue, let data = try? JSONEncoder().encode(workbench) {
        preferences.set(data, forKey: "workbenchLayout")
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
  private(set) var expectedMCUDraft = ""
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
  private var closingSerialDevices: [UUID: SerialDevice] = [:]
  private(set) var activeFlashConnection: ChipConnection?
  private(set) var serialConnected = false
  private(set) var isWaitingSerialReconnect = false
  private(set) var sendingSerial = false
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
  private(set) var buildToolsIssue: String?
  private(set) var programmerIssue: String?
  private(set) var buildGenerator: String?
  private(set) var buildToolsDescription: String?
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
  @ObservationIgnored private let serialConnector: SerialConnector
  @ObservationIgnored private let workflow = STM32Workflow()
  @ObservationIgnored private var hardwareSelection = HardwareAutoSelection()
  @ObservationIgnored private var hasCompletedHardwareScan = false
  @ObservationIgnored private var operation: Task<Void, Never>?
  @ObservationIgnored private var operationTarget: ChipConnection?
  private var optionBytesTask: Task<Void, Never>?
  @ObservationIgnored private var previousProjectBuildSizes: [String: (flash: Int?, ram: Int?)] =
    [:]
  @ObservationIgnored private var restoringProjectPreferences = false
  @ObservationIgnored private var targetDiscovery: Task<Void, Never>?
  @ObservationIgnored private var targetDiscoveryID = UUID()
  @ObservationIgnored private var serialReleaseTasks: [UUID: Task<Void, Never>] = [:]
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
  @ObservationIgnored private var serialReconnectTask: Task<Void, Never>?
  @ObservationIgnored private var serialReconnectDevice: SerialDevice?
  private typealias SerialMonitor = (device: SerialDevice, settings: SerialSettings)
  @ObservationIgnored private var pausedUARTMonitor: SerialMonitor?
  @ObservationIgnored private var uartApplicationStarted = false
  @ObservationIgnored private var artifactReadID = UUID()
  private var standaloneImage: (file: URL, address: UInt64?)?
  @ObservationIgnored private var chipTask: Task<Void, Never>?
  @ObservationIgnored private var activeChipConnection: ChipConnection?
  @ObservationIgnored private var programmerAvailable = false
  @ObservationIgnored private var cubeRefreshID = UUID()
  @ObservationIgnored private var serial: (any WorkspaceSerialConnection)?
  @ObservationIgnored private var serialID = UUID()
  @ObservationIgnored private var operationID = UUID()
  @ObservationIgnored private var noticeTask: Task<Void, Never>?

  init(
    preferences defaults: UserDefaults = .standard,
    discoverSerial: @escaping () -> [SerialDevice] = DeviceDiscovery.serial,
    discoverProbes: @escaping () -> [STLinkProbe] = DeviceDiscovery.probes,
    discoverDFU: @escaping () -> [DFUDevice] = DeviceDiscovery.dfuDevices,
    serialConnector: @escaping SerialConnector = {
      try SerialConnection(device: $0, settings: $1, receive: $2, disconnected: $3)
    }
  ) {
    preferences = defaults
    self.discoverSerial = discoverSerial
    self.discoverProbes = discoverProbes
    self.discoverDFU = discoverDFU
    self.serialConnector = serialConnector
    terminalUsesManagedTools = defaults.bool(forKey: "terminalUsesManagedTools")
    projectSortOrder =
      defaults.string(forKey: "projectSortOrder").flatMap(ProjectSortOrder.init(rawValue:))
      ?? .added
    let savedLayout = defaults.data(forKey: "workbenchLayout")
      .flatMap { try? JSONDecoder().decode(WorkbenchLayout.self, from: $0) }
    workbench = savedLayout.flatMap { $0.isValid ? $0 : nil } ?? WorkbenchLayout()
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

    buildToolsIssue = l10n.tr(.init("tools.checking", defaultValue: "Checking tools…"))
    programmerIssue = buildToolsIssue
    configuration.flash = initialFlash
    configuration.serial.baud = initialBaud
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
    Task { await refreshCube() }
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
    !running && !choosingFile && hardwareConfirmation == nil && optionBytesSession == nil
      && optionBytesTask == nil && !identifyingHardware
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
      !closingSerialDevices.values.contains(where: { $0.isSamePort(as: device) })
    else { return false }
    if case .uart(let target) = activeFlashConnection { return !target.isSamePort(as: device) }
    return true
  }
  var canChooseFirmware: Bool { canStartAction && programmerIssue == nil }
  var canCancelTask: Bool { running && !writing && operation != nil }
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
    canBuildProject && canUseProgrammer && expectedMCUIssue == nil
  }
  var canFlashLastArtifact: Bool {
    guard let artifact = lastArtifact else { return false }
    if standaloneImage?.file == artifact { return canChooseFirmware && !loadingCube }
    return canUseProgrammer && expectedMCUIssue == nil
  }
  var canResetTarget: Bool {
    canUseProgrammer && configuration.flash == .swd && expectedMCUIssue == nil
  }
  var canEraseFlash: Bool { canUseProgrammer && expectedMCUIssue == nil }
  var canDumpFlash: Bool { canUseProgrammer && expectedMCUIssue == nil }
  var canInspectOptionBytes: Bool {
    canUseProgrammer && (currentTarget.map(canInspectOptionBytes(for:)) ?? false)
  }
  var canExportArtifact: Bool { lastArtifact != nil && !choosingFile }

  private var normalizedExpectedMCU: String {
    expectedMCUDraft.trimmingCharacters(in: .whitespacesAndNewlines).uppercased()
  }

  var expectedMCUIssue: String? {
    let model = normalizedExpectedMCU
    guard !model.isEmpty, !ProjectConfiguration.isValidMCU(model) else { return nil }
    return l10n.tr(
      .init(
        "inspector.invalidMCUHint",
        defaultValue: "Enter a full STM32 part number, e.g. STM32F407VG."))
  }

  var detectedSingleMCUModel: String? {
    guard let target = currentTarget, let name = chipReadings[target.id]?.chip?.name else {
      return nil
    }
    let normalized = name.trimmingCharacters(in: .whitespacesAndNewlines).uppercased()
    guard !normalized.contains("/"), !normalized.contains("XX"),
      ProjectConfiguration.isValidMCU(normalized)
    else { return nil }
    return normalized
  }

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

  private var cubeCLI: CubeCLI? { CubeInstallation(directory: toolDirectory).cli }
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
    case .installingCube, nil:
      return false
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
      guard
        FileManager.default.fileExists(atPath: url.appendingPathComponent("CMakeLists.txt").path)
      else {
        throw TekmorError(
          l10n.tr(
            .init(
              "error.noCMakeLists",
              defaultValue:
                "No CMakeLists.txt found in the selected directory. Choose the project root.")))
      }
      if let oldPath, oldPath != url.path,
        let index = projectFolders.firstIndex(where: { $0.path == oldPath })
      {
        ProjectPreferences.relocate(from: oldPath, to: url.path, in: preferences)
        if projectFolders.contains(where: { $0.path == url.path }) {
          projectFolders.remove(at: index)
        } else {
          let previous = projectFolders[index]
          projectFolders[index] = ProjectFolder(
            path: url.path, tint: previous.tint, lastOpenedAt: previous.lastOpenedAt)
        }
      }
      let suggestedPresets = proposedPresets(in: url)
      let saved = ProjectPreferences.load(for: url.path, from: preferences)
      var nextConfiguration = saved?.configuration ?? defaultConfiguration()
      if nextConfiguration.cmake.configurePreset == nil,
        nextConfiguration.cmake.toolchainFile == nil
      {
        nextConfiguration.cmake.configurePreset = suggestedPresets.first
      }
      cancelSerialReconnect()
      setPendingAutoReconnect(nil)
      postFlashMonitor = nil
      dropSerial()
      restoringProjectPreferences = true
      project = url
      preferences.set(url.path, forKey: "lastProject")
      configuration = nextConfiguration
      expectedMCUDraft = nextConfiguration.mcu ?? ""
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
      } else {
        projectFolders.append(ProjectFolder(path: url.path, tint: .automatic, lastOpenedAt: .now))
      }
      output.clearLog()
      output.clearSerial()
      output.resetSearch()
      errorMessage = nil
      buildGenerator = nil
      buildToolsDescription = nil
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
    cancelSerialReconnect()
    setPendingAutoReconnect(nil)
    postFlashMonitor = nil
    dropSerial()
    if let project { terminals.remove(project) }
    restoringProjectPreferences = true
    project = nil
    showProjectArea()
    preferences.removeObject(forKey: "lastProject")
    configuration = defaultConfiguration()
    expectedMCUDraft = ""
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
    buildGenerator = nil
    buildToolsDescription = nil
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
        .init("panel.relocateProject", defaultValue: "Locate moved project folder"))
    ) { url in
      self.relocateProject(oldPath, to: url)
    }
  }

  func relocateProject(_ oldPath: String, to url: URL) {
    guard canStartAction, projectFolders.contains(where: { $0.path == oldPath }) else { return }
    loadProject(url.resolvingSymlinksInPath().standardizedFileURL, relocating: oldPath)
  }

  func openProjectInExternalEditor(_ customURL: URL? = nil) {
    guard let folder = customURL ?? project else { return }
    guard FileManager.default.fileExists(atPath: folder.path) else {
      reportError(
        l10n.tr(
          .init(
            "error.projectFolderMissing",
            defaultValue: "Project folder not found on disk. Locate or remove it from the sidebar.")
        ))
      return
    }
    if let scheme = externalEditor.urlScheme,
      let schemeURL = URL(string: "\(scheme)://"),
      let appURL = NSWorkspace.shared.urlForApplication(toOpen: schemeURL)
    {
      NSWorkspace.shared.open(
        [folder], withApplicationAt: appURL, configuration: .init(), completionHandler: nil)
      return
    }
    if externalEditor == .xcode {
      let process = Process()
      process.executableURL = URL(filePath: "/usr/bin/xed")
      process.arguments = [folder.path]
      if (try? process.run()) != nil { return }
    }
    NSWorkspace.shared.open(folder)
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

  func setExpectedMCUDraft(_ draft: String) {
    guard canStartAction, project != nil else { return }
    expectedMCUDraft = draft
    let model = normalizedExpectedMCU
    guard model.isEmpty || ProjectConfiguration.isValidMCU(model) else { return }
    let expected = model.isEmpty ? nil : model
    if configuration.mcu != expected { configuration.mcu = expected }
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
    buildGenerator = nil
    buildToolsDescription = nil
    scheduleTargetDiscovery(chooseDefaultPreset: false)
  }

  func chooseFirmware() {
    guard canChooseFirmware else { return }
    let panel = NSOpenPanel()
    panel.allowedContentTypes = ["elf", "axf", "out", "hex", "bin"].map {
      UTType(filenameExtension: $0) ?? .data
    }
    panel.message = l10n.tr(
      .init("panel.chooseFirmware", defaultValue: "Select an ELF, Intel HEX, or BIN firmware file"))
    chooseFile(using: panel) { url in
      self.openFirmware(url)
    }
  }

  func acceptDrop(_ urls: [URL]) -> Bool {
    guard canStartAction, urls.count == 1, let url = urls.first, url.isFileURL,
      let type = try? url.resourceValues(forKeys: [.isDirectoryKey, .isRegularFileKey])
    else { return false }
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
    dialog.allowedContentTypes = ["bin", "hex"].map { UTType(filenameExtension: $0) ?? .data }
    dialog.nameFieldStringValue = "\(sanitized)-flash-backup.bin"
    dialog.message = l10n.tr(
      .init(
        "panel.dumpFlash",
        defaultValue: "Choose a .bin or .hex destination for the target Flash backup"))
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
      return !closingSerialDevices.values.contains(where: { $0.isSamePort(as: device) })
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
      var monitor: SerialMonitor?
      defer {
        self.resumeUARTMonitor(monitor)
        if self.optionBytesSession?.id == sessionID {
          self.optionBytesSession?.loading = false
        }
        self.optionBytesTask = nil
      }
      do {
        try Task.checkCancellation()
        if let programmerIssue = self.programmerIssue { throw TekmorError(programmerIssue) }
        let cube = CubeProgrammer(cli: try self.requireCube())
        let reading = self.chipTask
        reading?.cancel()
        await reading?.value
        try Task.checkCancellation()
        monitor = await self.releaseUARTMonitor(for: connection)
        try Task.checkCancellation()
        let info = try await cube.readOptionBytes(
          connection, options: self.configuration.flashOptions,
          log: self.logger(token: self.operationID))
        try Task.checkCancellation()
        guard self.optionBytesSession?.id == sessionID else { return }
        self.optionBytesSession?.result = .success(info)
      } catch is CancellationError {
      } catch {
        guard self.optionBytesSession?.id == sessionID else { return }
        self.optionBytesSession?.result = .failure(TekmorError(error.localizedDescription))
      }
    }
  }

  var identifiedHardwareChip: ChipInformation? {
    try? hardwareTargetRead?.get()
  }

  func identifyHardwareTarget(_ confirmation: HardwareConfirmation) async {
    guard hardwareConfirmation?.id == confirmation.id, let connection = confirmation.connection,
      !identifyingHardware
    else { return }

    identifyingHardware = true
    hardwareTargetRead = nil
    var monitor: SerialMonitor?
    defer {
      resumeUARTMonitor(monitor)
      identifyingHardware = false
      scheduleChipRead()
    }
    do {
      if let programmerIssue { throw TekmorError(programmerIssue) }
      let cube = CubeProgrammer(cli: try requireCube())
      let reading = chipTask
      reading?.cancel()
      await reading?.value
      try Task.checkCancellation()
      refreshDevices(autoSelect: false)
      guard currentTarget == connection else { throw TekmorError(changedTargetMessage) }
      monitor = await releaseUARTMonitor(for: connection)
      try Task.checkCancellation()
      let chip = try await cube.identifyTarget(
        connection, options: configuration.flashOptions, log: logger(token: operationID))
      try Task.checkCancellation()
      guard hardwareConfirmation?.id == confirmation.id else { return }
      receive(.chipRead(connection, chip))
      hardwareTargetRead = .success(chip)
    } catch {
      guard !Task.isCancelled, hardwareConfirmation?.id == confirmation.id else { return }
      hardwareTargetRead = .failure(TekmorError(error.localizedDescription))
    }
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
    hardwareConfirmation = HardwareConfirmation(
      id: confirmation.id, action: confirmation.action, connection: connection,
      initialAddress: confirmation.initialAddress)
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

  private var currentTarget: ChipConnection? {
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
    terminals.open(
      for: project, directory: terminalDirectory, restart: restart,
      managedTools: terminalUsesManagedTools ? cubeCLI : nil,
      useManagedPath: terminalUsesManagedTools)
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
    case .installCube, .installBundle, .prepareAllTools:
      guard !loadingCube else { return }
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
      guard canChooseFirmware, standalone ? confirmedTarget != nil : expectedMCUIssue == nil
      else { return }
    }
    switch action {
    case .run, .flash, .resetTarget, .eraseFlash, .dumpFlash:
      guard let target = expectedTarget ?? currentTarget else {
        reportError(flashSelectionIssue ?? changedTargetMessage)
        return
      }
      operationTarget = target
    default:
      break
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
    case .inspect, .reconfigure, .cleanProjectCache, .build, .run, .flash, .resetTarget,
      .eraseFlash, .dumpFlash:
      showProjectArea()
      revealConsoleOutput(.buildLog)
    }
    let startedAt = ContinuousClock.now
    let recordsBuildDuration: Bool =
      switch action {
      case .inspect, .reconfigure, .build, .run, .flash, .resetTarget, .eraseFlash, .dumpFlash: true
      case .cleanProjectCache, .installCube, .installBundle, .prepareAllTools: false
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
        operationTarget = nil
        pausedUARTMonitor = nil
        operation = nil
        refreshDevices()
        if shouldResumeDiscovery, targets.isEmpty { scheduleTargetDiscovery() }
      }
      do {
        await discovery?.value
        await reading?.value
        try Task.checkCancellation()
        try await perform(action, confirmedTarget: confirmedTarget, token: token)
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
    guard !writing else { return }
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
      return serial?.device.isSamePort(as: device) != true
        && !closingSerialDevices.values.contains(where: { $0.isSamePort(as: device) })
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
    guard programmerAvailable, cubeCLI != nil else {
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
        guard let cli = self.cubeCLI else {
          throw TekmorError(
            self.l10n.tr(.init("cube.installInTools", defaultValue: "Install CubeCLI in Tools.")))
        }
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
      cancelSerialReconnect()
      pausedUARTMonitor = nil
      dropSerial()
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
    guard !serialConnected else { return }
    let closing = closingSerialDevices.compactMap { id, port in
      port.isSamePort(as: device) ? serialReleaseTasks[id] : nil
    }
    if closing.isEmpty {
      toggleSerial()
    } else {
      cancelSerialReconnect()
      serialReconnectTask = Task { [weak self] in
        for release in closing { await release.value }
        guard let self, !Task.isCancelled, self.selectedSerial == device, !self.serialConnected
        else { return }
        self.serialReconnectTask = nil
        self.toggleSerial()
      }
    }
  }

  func updateSerialSettings(_ mutate: (inout SerialSettings) -> Void) {
    guard canSelectMonitorPort else { return }
    var next = configuration.serial
    mutate(&next)
    guard next != configuration.serial, (try? next.validate()) != nil else { return }
    let reconnectTarget =
      serialConnected ? (serial?.device ?? selectedSerial) : serialReconnectDevice
    configuration.serial = next
    guard let device = reconnectTarget else { return }
    serialReconnectTask?.cancel()
    serialReconnectDevice = device
    let closing = dropSerial()
    let pendingReleases = closingSerialDevices.compactMap { id, port in
      port.isSamePort(as: device) ? serialReleaseTasks[id] : nil
    }
    serialReconnectTask = Task { [weak self] in
      await closing?.value
      for release in pendingReleases { await release.value }
      guard let self, !Task.isCancelled else { return }
      self.serialReconnectDevice = nil
      self.serialReconnectTask = nil
      guard self.canToggleSerial, !self.serialConnected,
        self.selectedSerial == device, self.configuration.serial == next
      else { return }
      do {
        try self.connectSerial(device)
      } catch {
        self.reportError(error.localizedDescription)
      }
    }
  }

  private func cancelSerialReconnect() {
    serialReconnectTask?.cancel()
    serialReconnectTask = nil
    serialReconnectDevice = nil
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
    } catch {
      // Keep waiting; macOS USB serial drivers may briefly return EBUSY right after enumeration.
    }
  }

  func toggleSerial() {
    guard canToggleSerial else { return }
    cancelSerialReconnect()
    postFlashMonitor = nil
    if isWaitingSerialReconnect {
      setPendingAutoReconnect(nil)
      return
    }
    if serialConnected {
      setPendingAutoReconnect(nil)
      dropSerial()
      return
    }
    if let reading = chipTask {
      reading.cancel()
      let selected = selectedSerial
      Task {
        await reading.value
        if canToggleSerial, !serialConnected, selectedSerial == selected { toggleSerial() }
      }
      return
    }
    do {
      guard let device = selectedSerial else {
        throw TekmorError(
          l10n.tr(
            .init("error.selectMonitorSerial", defaultValue: "Select a serial port to listen on.")))
      }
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
    saveSerialPreferences()
  }

  func removeSerialSnippet(_ id: UUID) {
    serialSnippets.removeAll { $0.id == id }
    saveSerialPreferences()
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
    guard serialConnected, !sendingSerial, let serial else { return }
    let bytes: Data
    do {
      bytes = try command.payload()
    } catch {
      reportError(error.localizedDescription)
      return
    }
    let key = project
    let identity = serialID
    sendingSerial = true
    Task { [weak self] in
      guard let self else { return }
      defer { if self.serialID == identity { self.sendingSerial = false } }
      do {
        try await serial.send(bytes)
        if self.serialID == identity {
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
      } catch {
        if self.serialID == identity { self.reportError(error.localizedDescription) }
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
      await self.refreshCube()
    }
  }

  func resetToolDirectory() {
    guard canStartAction, !loadingCube else { return }
    toolDirectory = CubeInstallation.defaultDirectory
    preferences.removeObject(forKey: "toolDirectory")
    invalidateToolchainSelection()
    Task { await refreshCube() }
  }

  private func invalidateToolchainSelection() {
    _ = cancelTargetDiscovery()
    targets = []
    buildGenerator = nil
    buildToolsDescription = nil
  }

  private func refreshCube() async {
    guard !loadingCube else { return }
    let token = UUID()
    let directory = toolDirectory
    cubeRefreshID = token
    loadingCube = true
    programmerAvailable = false
    buildToolsIssue = l10n.tr(.init("tools.checking", defaultValue: "Checking tools…"))
    programmerIssue = buildToolsIssue
    defer {
      if cubeRefreshID == token {
        loadingCube = false
        hasCheckedCube = true
        if targets.isEmpty { scheduleTargetDiscovery() }
      }
    }
    if let cli = CubeInstallation(directory: directory).cli {
      var detectedVersion: String?
      do {
        let version = try await cli.version()
        guard cubeRefreshID == token, directory == toolDirectory else { return }
        detectedVersion = version
        cubeVersion = version
        cubeMessageState = nil
        let tools = try await cli.toolStatus()
        guard cubeRefreshID == token, directory == toolDirectory else { return }
        applyToolStatus(tools)
        scheduleChipRead()
        return
      } catch {
        guard cubeRefreshID == token, directory == toolDirectory else { return }
        cubeVersion = detectedVersion
        cubeMessageState = detectedVersion == nil ? .custom(error.localizedDescription) : nil
        buildBundleRows = CubeCLI.defaultBuildBundles
        programmerBundleRows = CubeCLI.defaultProgrammerBundles
        buildToolsIssue = error.localizedDescription
        programmerIssue = error.localizedDescription
      }
    } else {
      cubeVersion = nil
      cubeMessageState = .notFound
      buildBundleRows = CubeCLI.defaultBuildBundles
      programmerBundleRows = CubeCLI.defaultProgrammerBundles
      buildToolsIssue = l10n.tr(
        .init("cube.installInTools", defaultValue: "Install CubeCLI in Tools."))
      programmerIssue = buildToolsIssue
    }
    scheduleChipRead()
  }

  func refreshTools() async {
    guard canStartAction, !loadingCube else { return }
    statusState = .verifyingTools
    await refreshCube()
    if !running {
      statusState =
        missingRequiredToolCount == 0
        ? .toolsReady : .unavailableTools(missingRequiredToolCount)
    }
  }

  private func applyToolStatus(_ tools: CubeToolStatus) {
    buildBundleRows = tools.buildBundles
    programmerBundleRows = tools.programmerBundles
    buildToolsIssue = tools.buildIssue
    programmerIssue = tools.programmerIssue
    programmerAvailable = tools.programmerIssue == nil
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
      let process = Process()
      process.executableURL = URL(filePath: "/usr/bin/xed")
      process.arguments = ["--line", "\(location.line)", fileURL.path]
      process.terminationHandler = { process in
        guard process.terminationStatus != 0 else { return }
        Task { @MainActor in Self.openSourceFileWithDefaultEditor(fileURL) }
      }
      if (try? process.run()) != nil {
        return
      }
    }

    Self.openSourceFileWithDefaultEditor(fileURL)
  }

  private static func openSourceFileWithDefaultEditor(_ fileURL: URL) {
    let resolved = fileURL.resolvingSymlinksInPath()
    let values = try? resolved.resourceValues(forKeys: [.contentTypeKey, .isExecutableKey])
    let type = values?.contentType
    let workspace = NSWorkspace.shared
    // Keep executable scripts and other launchable files in a text editor.
    if type?.conforms(to: .plainText) == true,
      type?.conforms(to: .shellScript) == false,
      values?.isExecutable == false
    {
      workspace.open(resolved)
    } else if let editor = workspace.urlForApplication(withBundleIdentifier: "com.apple.TextEdit") {
      workspace.open(
        [resolved], withApplicationAt: editor, configuration: .init(), completionHandler: nil)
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

  func measureBuildCacheBytes() async -> Int64 {
    let cacheURL = CMakeBuild.defaultCache
    return await Task.detached(priority: .utility) {
      Self.directorySize(at: cacheURL)
    }.value
  }

  private nonisolated static func directorySize(at url: URL) -> Int64 {
    let fm = FileManager.default
    guard fm.fileExists(atPath: url.path),
      let enumerator = fm.enumerator(
        at: url,
        includingPropertiesForKeys: [.isRegularFileKey, .totalFileAllocatedSizeKey, .fileSizeKey],
        options: []
      )
    else {
      return 0
    }
    var total: Int64 = 0
    for case let fileURL as URL in enumerator {
      guard
        let values = try? fileURL.resourceValues(forKeys: [
          .isRegularFileKey, .totalFileAllocatedSizeKey, .fileSizeKey,
        ]),
        values.isRegularFile == true
      else { continue }
      total += Int64(values.totalFileAllocatedSize ?? values.fileSize ?? 0)
    }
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
        let cache = CMakeBuild.defaultCache
        if FileManager.default.fileExists(atPath: cache.path) {
          try FileManager.default.removeItem(at: cache)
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
      let image = try? await Task.detached(priority: .userInitiated) {
        try FirmwareImage(file: file, binaryAddress: address)
      }.value
      guard let self, self.artifactReadID == token, self.lastArtifact == file else { return }
      self.firmwareByteCount = image?.byteCount
      self.firmwareFlashBytes = image?.internalFlashBytes
      self.firmwareRAMBytes = image?.staticRAMBytes
      self.firmwareSections = image?.sections ?? []
      self.firmwareRanges = image?.ranges ?? []
      if let deltaKey {
        let currentFlash = image?.internalFlashBytes ?? image?.byteCount
        let currentRAM = image?.staticRAMBytes
        if let previous = self.previousProjectBuildSizes[deltaKey] {
          if let currentFlash, let prevFlash = previous.flash {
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
    dialog.allowedContentTypes = [UTType(filenameExtension: ext) ?? .data]
    dialog.nameFieldStringValue = "\(stem).\(ext)"
    chooseFile(using: dialog) { destination in
      do {
        let result: (data: Data, baseAddress: UInt64?) = try await Task.detached(
          priority: .userInitiated
        ) {
          let image = try FirmwareImage(file: artifact, binaryAddress: binaryAddress)
          switch format {
          case .hex:
            return (image.intelHEX(), nil)
          case .bin:
            let binary = try image.flatBinary()
            return (binary.data, binary.baseAddress)
          }
        }.value
        try result.data.write(to: destination, options: .atomic)
        if let base = result.baseAddress {
          let addrText = String(format: "0x%08llX", base)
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
    _ action: Action, confirmedTarget: STM32Workflow.ConfirmedTarget?, token: UUID
  ) async throws {
    switch action {
    case .installCube, .installBundle, .prepareAllTools:
      do {
        switch action {
        case .installCube:
          statusState = .installingTool("STM32CubeCLI")
          try await CubeInstallation(directory: toolDirectory).install(
            log: toolLogger(token: token))
        case .installBundle(let name):
          statusState = .installingTool(name)
          try await requireCube().installBundle(name, log: toolLogger(token: token))
        case .prepareAllTools:
          if cubeCLI == nil {
            statusState = .installingTool("STM32CubeCLI")
            try await CubeInstallation(directory: toolDirectory).install(
              log: toolLogger(token: token))
            await refreshCube()
            try Task.checkCancellation()
          }
          statusState = .preparing
          try await requireCube().prepareAllTools(log: toolLogger(token: token))
        default: break
        }
        await refreshCube()
        switch action {
        case .installCube:
          statusState = .custom(
            l10n.tr(.init("status.cubeInstalled", defaultValue: "CubeCLI installed")))
        case .installBundle(let name):
          statusState = .toolInstalled(name)
        case .prepareAllTools:
          statusState = .toolsReady
        default: break
        }
      } catch {
        await refreshCube()
        throw error
      }
    case .flash(let file, let address, let standalone):
      try await performWorkflow(
        .flash(file, address: address, standalone: standalone), confirmedTarget: confirmedTarget,
        token: token)
    case .inspect:
      try await performWorkflow(.inspect, token: token)
    case .reconfigure:
      try await performWorkflow(.reconfigure, token: token)
    case .cleanProjectCache:
      guard let project else { return }
      if standaloneImage == nil { receive(.clearArtifact) }
      buildGenerator = nil
      buildToolsDescription = nil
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
      try await performWorkflow(.resetTarget, token: token)
    case .eraseFlash:
      try await performWorkflow(.eraseFlash, confirmedTarget: confirmedTarget, token: token)
    case .dumpFlash(let destination):
      defer { resumeUARTMonitor(pausedUARTMonitor) }
      try await performWorkflow(.dumpFlash(destination), token: token)
    case .build:
      try await performWorkflow(.build, token: token)
    case .run:
      try await performWorkflow(.run, token: token)
    }
  }

  private func performWorkflow(
    _ action: STM32Workflow.Action, confirmedTarget: STM32Workflow.ConfirmedTarget? = nil,
    token: UUID
  ) async throws {
    let context = STM32Workflow.Context(
      project: project, configuration: configuration, cube: cubeCLI,
      confirmedTarget: confirmedTarget)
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
    } catch {
      // A newly enumerated device may need another scan before its port can be opened.
    }
  }

  private func isSerialPortAvailable(_ device: SerialDevice) -> Bool {
    if case .uart(let active) = activeFlashConnection, active.isSamePort(as: device) {
      return false
    }
    if case .uart(let active) = activeChipConnection, active.isSamePort(as: device) {
      return false
    }
    return !closingSerialDevices.values.contains { $0.isSamePort(as: device) }
  }

  private func resumeUARTMonitor(_ paused: SerialMonitor?) {
    guard let paused else { return }
    refreshDevices(autoSelect: false)
    guard let selected = selectedSerial,
      selected == paused.device, serial == nil, configuration.serial == paused.settings
    else { return }
    do {
      try connectSerial(selected)
      setPendingAutoReconnect(nil)
    } catch {
      reportError(error.localizedDescription, logDestination: .build)
    }
  }

  private func releaseUARTMonitor(for connection: ChipConnection) async -> SerialMonitor? {
    guard case .uart(let device) = connection else { return nil }
    var monitor: SerialMonitor?
    if let activePort = serial?.device, activePort.isSamePort(as: device) {
      monitor = (activePort, configuration.serial)
      dropSerial()
    }
    let pending = closingSerialDevices.compactMap { id, port in
      port.isSamePort(as: device) ? serialReleaseTasks[id] : nil
    }
    for release in pending { await release.value }
    return monitor
  }

  private func connectSerial(_ device: SerialDevice) throws {
    let identity = UUID()
    serialID = identity
    let inbox = SerialInbox()
    output.serialInbox = inbox
    let receive: @Sendable (Data) -> Void = {
      [weak self] bytes in
      guard inbox.append(bytes) else { return }
      Task { @MainActor in
        try? await Task.sleep(for: .milliseconds(24))
        guard let self, self.output.serialInbox === inbox else { return }
        self.flushPendingSerial(scheduled: true)
      }
    }
    let disconnected: ToolLog = { [weak self] message in
      Task { @MainActor in
        guard let self, self.serialID == identity else { return }
        let shouldReconnect = self.autoReconnectSerial
        self.dropSerial()
        if shouldReconnect {
          self.setPendingAutoReconnect(device)
          self.output.appendSerialNotice(
            self.l10n.tr(
              .init(
                "log.serialReconnectingHint",
                defaultValue: "\(message) Waiting to reconnect…")),
            timestamp: self.currentSerialTimestamp(),
            showTimestamp: self.showTimestamps)
        } else {
          self.output.appendSerialNotice(
            self.l10n.tr(
              .init(
                "log.serialDisconnectedHint",
                defaultValue: "\(message) Reconnect it to resume listening.")),
            timestamp: self.currentSerialTimestamp(),
            showTimestamp: self.showTimestamps)
        }
        self.refreshDevices()
      }
    }
    serial = try serialConnector(device, configuration.serial, receive, disconnected)
    serialConnected = true
  }

  @discardableResult
  private func dropSerial() -> Task<Void, Never>? {
    flushPendingSerial()
    output.finishSerialStream()
    output.serialInbox = SerialInbox()
    let connection = serial
    serial = nil
    serialID = UUID()
    serialConnected = false
    sendingSerial = false
    guard let connection else { return nil }
    let releaseID = UUID()
    closingSerialDevices[releaseID] = connection.device
    let task = Task { [weak self] in
      await connection.close()
      self?.closingSerialDevices.removeValue(forKey: releaseID)
      self?.serialReleaseTasks.removeValue(forKey: releaseID)
    }
    serialReleaseTasks[releaseID] = task
    return task
  }

  private func requireCube() throws -> CubeCLI {
    guard let cli = cubeCLI else {
      throw TekmorError(
        l10n.tr(.init("cube.installInTools", defaultValue: "Install CubeCLI in Tools.")))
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
      Task { @MainActor in
        try? await Task.sleep(for: .milliseconds(33))
        guard let self, self.operationID == token, self.output.logInbox === inbox else { return }
        self.output.flushLog(scheduled: true)
      }
    }
  }

  private func toolLogger(token: UUID) -> ToolLog {
    let inbox = output.toolLogInbox
    return { [weak self] text in
      guard inbox.append(text) else { return }
      Task { @MainActor in
        try? await Task.sleep(for: .milliseconds(33))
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

  private func saveSerialPreferences() {
    guard !restoringProjectPreferences else { return }
    if project != nil {
      saveProjectPreferences()
    } else {
      preferences.set(output.serialFormat.rawValue, forKey: "serialReceiveFormat")
      preferences.set(serialCommand.format.rawValue, forKey: "serialSendFormat")
      preferences.set(serialCommand.lineEnding.rawValue, forKey: "serialLineEnding")
      if let data = try? JSONEncoder().encode(serialSnippets) {
        preferences.set(data, forKey: "standaloneSerialSnippets")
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
    let snippets =
      preferences.data(forKey: "standaloneSerialSnippets").flatMap {
        try? JSONDecoder().decode([SerialSnippet].self, from: $0)
      } ?? []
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
    guard !restoringProjectPreferences, let project, (try? configuration.validate()) != nil
    else { return }
    ProjectPreferences(
      configuration: configuration,
      monitorPort: serialPath,
      flashPort: flashSerialPath,
      dfuSerialNumber: preferredDFUSerialNumber,
      receiveFormat: output.serialFormat,
      sendFormat: serialCommand.format,
      lineEnding: serialCommand.lineEnding,
      snippets: serialSnippets
    ).save(for: project.path, in: preferences)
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
    guard !loadingCube, !running, buildToolsIssue == nil, let cli = cubeCLI else { return }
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
        let builder = CMakeBuild()
        let names = CMakeBuild.sortedPresets(try await builder.presets(in: project, cli: cli))
        var current = options
        if current.toolchainFile == nil, current.configurePreset == nil, chooseDefaultPreset {
          current.configurePreset = names.first
        }
        guard targetDiscoveryID == token else { return }
        presets = names
        configuration.cmake.configurePreset = current.configurePreset
        try current.validateConfigurePreset(in: names)
        guard current.configurePreset != nil || current.toolchainFile != nil else {
          receive(.targets([], selected: nil))
          return
        }
        let selection = try await builder.configure(
          project: project, options: current, cli: cli, preferCached: true)
        guard targetDiscoveryID == token, !Task.isCancelled else { return }
        let selected = configuration.cmake.target.flatMap {
          selection.targets.contains($0) ? $0 : nil
        }
        receive(
          .configuredBuild(
            generator: selection.generator, toolsDescription: selection.toolsDescription))
        receive(
          .targets(
            selection.targets,
            selected: selection.targets.count == 1 ? selection.targets.first : selected))
      } catch is CancellationError {
      } catch {
        guard targetDiscoveryID == token else { return }
        // An unsuccessful configure cannot tell whether the saved target still exists.
        targets = []
      }
    }
  }

  private func proposedPresets(in project: URL) -> [String] {
    struct File: Decodable {
      struct Entry: Decodable {
        let name: String
        let hidden: Bool?
      }
      let configurePresets: [Entry]?
    }
    let names = ["CMakePresets.json", "CMakeUserPresets.json"].flatMap { filename -> [String] in
      guard let data = try? Data(contentsOf: project.appendingPathComponent(filename)),
        let parsed = try? JSONDecoder().decode(File.self, from: data)
      else { return [] }
      return (parsed.configurePresets ?? []).filter { $0.hidden != true }.map(\.name)
    }
    return CMakeBuild.sortedPresets(names)
  }

  private func flashNotice(_ message: String) {
    noticeTask?.cancel()
    copiedNotice = message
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
    if let operationTarget, operationTarget != currentTarget {
      throw TekmorError(changedTargetMessage)
    }
    if let issue = flashSelectionIssue { throw TekmorError(issue) }
    guard let connection = currentTarget, method == configuration.flash else {
      throw TekmorError(changedTargetMessage)
    }
    return (connection, probes.count)
  }

  func prepareProgrammerConnection(_ connection: ChipConnection) async throws {
    activeFlashConnection = connection
    pausedUARTMonitor = await releaseUARTMonitor(for: connection)
    try Task.checkCancellation()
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
    case .configuredBuild(let generator, let toolsDescription):
      buildGenerator = generator
      buildToolsDescription = toolsDescription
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
        try? connectSerial(device)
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
