import Foundation
import SwiftUI
import TekmorCore
import Testing

@testable import Tekmor

@MainActor
struct SerialMonitorWorkspaceTests {
  private func makeIsolatedDefaults() throws -> (defaults: UserDefaults, suiteName: String) {
    let suiteName = "app.tekmor.tests.\(UUID().uuidString)"
    let defaults = try #require(UserDefaults(suiteName: suiteName))
    defaults.removePersistentDomain(forName: suiteName)
    return (defaults, suiteName)
  }

  private func makeWorkspace(
    defaults: UserDefaults,
    devices: @escaping () -> [SerialDevice] = { [] },
    probes: @escaping () -> [STLinkProbe] = { [] }
  ) throws -> Workspace {
    try #require(Workspace.isHostingAppTests)
    return Workspace(preferences: defaults, discoverSerial: devices, discoverProbes: probes)
  }

  @MainActor
  private final class SerialFixture {
    var devices: [SerialDevice] = []
    private(set) var openedDevice: SerialDevice?
    var disconnect: ToolLog?
    var nextOpenError: NSError?

    func connect(
      _ device: SerialDevice, _ settings: SerialSettings,
      _ receive: @escaping @Sendable (Data) -> Void, _ disconnected: @escaping ToolLog
    ) throws -> any WorkspaceSerialConnection {
      if let nextOpenError {
        self.nextOpenError = nil
        throw nextOpenError
      }
      openedDevice = device
      disconnect = disconnected
      return SerialMonitorTestConnection()
    }
  }

  private func waitFor(
    _ condition: () -> Bool, sourceLocation: SourceLocation = #_sourceLocation
  ) async throws {
    let deadline = ContinuousClock.now + .seconds(2)
    while !condition(), .now < deadline {
      try await Task.sleep(for: .milliseconds(10))
    }
    if !condition() {
      Issue.record(
        "Timed out waiting for workspace serial condition.", sourceLocation: sourceLocation)
    }
  }

  private func makeProjectDirectory() throws -> URL {
    let directory = FileManager.default.temporaryDirectory
      .appendingPathComponent("TekmorSerialTests-\(UUID().uuidString)", isDirectory: true)
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: false)
    try "cmake_minimum_required(VERSION 3.22)\nproject(Demo C)\n".write(
      to: directory.appendingPathComponent("CMakeLists.txt"), atomically: true, encoding: .utf8)
    return directory
  }

  @Test(arguments: [AppLanguage.english, .zhHans], [1.0, 2.0])
  func serialSendControlsFitAtTheMinimumSplitWidth(language: AppLanguage, scale: CGFloat) throws {
    let (defaults, name) = try makeIsolatedDefaults()
    defer { defaults.removePersistentDomain(forName: name) }
    let workspace = try makeWorkspace(defaults: defaults)
    workspace.serialCommand = SerialCommand(
      input: String(repeating: "AB ", count: 100), format: .hex, lineEnding: .crlf)
    let l10n = AppL10n(language: language)
    let composer = NSHostingController(
      rootView: SerialComposer(workspace: workspace)
        .environment(\.l10n, l10n).environment(\.locale, l10n.locale)
        .environment(\.workbenchTextScale, scale))
    let width = SerialComposer.minimumWidth(at: scale)
    #expect(composer.sizeThatFits(in: CGSize(width: width, height: 200)).width <= width)
  }

  @Test func workspaceOutputParsesANSIStripsEscapesCountsTXAndFiltersSerialLines() {
    let output = WorkspaceOutput()
    _ = output.serialInbox.append(Data("\u{1B}[31m[ERR] sensor\u{1B}[0m\n[INFO] ok\n".utf8))
    #expect(output.flushSerial(timestamp: "10:00:00", showTimestamp: true))

    #expect(output.serialLines.map(\.text) == ["[ERR] sensor", "[INFO] ok"])
    #expect(output.serialLines[0].styleRuns.first?.style.foreground == .red)
    #expect(output.serialLines[1].styleRuns.isEmpty)

    // Raw HEX mode preserves the original wire bytes including ESC (0x1B).
    output.serialFormat = .hex
    #expect(output.serialLines.first?.text.hasPrefix("1B 5B 33 31 6D") == true)
    output.serialFormat = .text

    // Local TX echo records direction and byte counters.
    output.appendSerialTX(
      text: "AT+VER", hex: "41 54 2B 56 45 52 0D 0A", byteCount: 8, timestamp: "10:00:01",
      showTimestamp: true, echo: true)
    output.appendSerialTX(
      text: "silent", hex: "73 69 6C 65 6E 74", byteCount: 6, timestamp: "10:00:02",
      showTimestamp: true, echo: false)
    #expect(output.serialTXByteCount == 14)
    #expect(output.serialTXCount == 2)
    #expect(output.serialLines.last?.kind == .tx)
    #expect(output.serialLines.last?.text == "AT+VER")

    // Live serial filtering narrows visible lines and resets cleanly when closing search.
    output.serialSearchQuery = "err"
    output.serialFilterEnabled = true
    #expect(output.isSerialFiltering)
    #expect(output.filteredSerialLines(includeTimestamps: true).map(\.text) == ["[ERR] sensor"])

    output.setShowsSearch(false, isSerial: true)
    #expect(!output.isSerialFiltering)
    #expect(output.filteredSerialLines(includeTimestamps: true).count == 3)
  }

  @Test func serialTextWarningAppearsForUnreadableReportsAndClearsOnReadableText() {
    let output = WorkspaceOutput()
    let start = ContinuousClock.now
    let report = Data([0, 0xFF, 0, 0xFF, 0, 1, 0x7F, 0xFF])
    for index in 0..<7 {
      receive(report, into: output, at: start + .milliseconds(index * 100))
      #expect(!output.showsSerialTextWarning)
    }
    receive(report, into: output, at: start + .milliseconds(700))
    #expect(output.showsSerialTextWarning)
    #expect(output.serialByteCount == 64)
    #expect(output.serialLineCount == 0)

    receive(Data("Distance: 100.0 cm".utf8), into: output, at: start + .milliseconds(800))
    #expect(!output.showsSerialTextWarning)
    #expect(output.serialLines.last?.text.hasSuffix("Distance: 100.0 cm") == true)
  }

  @Test func serialTextWarningUsesRecentSamplesAndRequiresMoreThanEightyPercent() {
    let output = WorkspaceOutput()
    let start = ContinuousClock.now
    receive(Data(repeating: 0, count: 40), into: output, at: start)
    receive(Data(repeating: 0xFF, count: 40), into: output, at: start + .seconds(2))
    #expect(!output.showsSerialTextWarning)

    receive(Data(repeating: 65, count: 20), into: output, at: start + .milliseconds(2100))
    receive(Data(repeating: 0, count: 40), into: output, at: start + .milliseconds(2200))
    #expect(!output.showsSerialTextWarning)
    receive(Data([0]), into: output, at: start + .milliseconds(2300))
    #expect(output.showsSerialTextWarning)
  }

  @Test func serialTextWarningIgnoresValidWhitespaceANSIAndSplitUTF8() {
    let output = WorkspaceOutput()
    let start = ContinuousClock.now
    receive(Data(String(repeating: "\u{1B}[0m", count: 20).utf8), into: output, at: start)
    receive(Data([0]), into: output, at: start)
    #expect(!output.showsSerialTextWarning)

    let report = Data("\u{1B}[32m距离 100.0 cm\t\u{1B}[0m\r\n".utf8)
    for index in 1...8 {
      let instant = start + .milliseconds(index * 100)
      receive(Data(report.prefix(2)), into: output, at: instant)
      receive(Data(report[2..<6]), into: output, at: instant)
      receive(Data(report.dropFirst(6)), into: output, at: instant)
      #expect(!output.showsSerialTextWarning)
    }
    #expect(output.serialLineCount == 8)
    #expect(output.serialLines.last?.text == "距离 100.0 cm\t")
  }

  @Test func serialTextWarningResetsForHEXClearAndClose() {
    let output = WorkspaceOutput()
    let unreadable = Data(repeating: 0, count: 64)
    let fragment = Data(unreadable.prefix(32))
    receive(unreadable, into: output)
    #expect(output.showsSerialTextWarning)

    output.serialFormat = .hex
    receive(unreadable, into: output)
    #expect(!output.showsSerialTextWarning)
    #expect(output.serialLines.last?.text == String(repeating: "00 ", count: 15) + "00")
    output.serialFormat = .text
    receive(fragment, into: output)
    #expect(!output.showsSerialTextWarning)
    receive(fragment, into: output)
    #expect(output.showsSerialTextWarning)

    output.clearSerial()
    receive(fragment, into: output)
    #expect(!output.showsSerialTextWarning)
    receive(fragment, into: output)
    #expect(output.showsSerialTextWarning)

    output.finishSerialStream()
    receive(fragment, into: output)
    #expect(!output.showsSerialTextWarning)
  }

  private func receive(
    _ data: Data, into output: WorkspaceOutput, at instant: ContinuousClock.Instant = .now
  ) {
    _ = output.serialInbox.append(data)
    #expect(output.flushSerial(timestamp: "", showTimestamp: false, at: instant))
  }

  @Test func workspacePersistsSerialFormatsSnippetsAndSettingsAcrossRestarts() throws {
    let (defaults, suite) = try makeIsolatedDefaults()
    defer { defaults.removePersistentDomain(forName: suite) }

    let projectDir = try makeProjectDirectory()
    defer { try? FileManager.default.removeItem(at: projectDir) }

    let first = try makeWorkspace(defaults: defaults)
    #expect(first.autoReconnectSerial)
    #expect(first.autoMonitorAfterFlash)
    #expect(first.showSerialLocalEcho)

    // Standalone serial preferences and snippets persist in UserDefaults.
    first.setSerialReceiveFormat(.hex)
    first.serialCommand.format = .hex
    first.serialCommand.lineEnding = .cr
    first.addSerialSnippet(
      name: "Query",
      command: SerialCommand(input: "01 03", format: .hex, lineEnding: .none))
    first.autoReconnectSerial = false
    first.autoMonitorAfterFlash = false
    first.showSerialLocalEcho = false

    let relaunched = try makeWorkspace(defaults: defaults)
    #expect(relaunched.output.serialFormat == .hex)
    #expect(relaunched.serialCommand.format == .hex)
    #expect(relaunched.serialCommand.lineEnding == .cr)
    #expect(relaunched.serialSnippets.count == 1)
    #expect(relaunched.serialSnippets.first?.name == "Query")
    #expect(!relaunched.autoReconnectSerial)
    #expect(!relaunched.autoMonitorAfterFlash)
    #expect(!relaunched.showSerialLocalEcho)

    // Project-specific serial formats and snippets persist via ProjectPreferences.
    #expect(relaunched.acceptDrop([projectDir]))
    relaunched.setSerialReceiveFormat(.text)
    relaunched.serialCommand.format = .text
    relaunched.serialCommand.lineEnding = .crlf
    relaunched.addSerialSnippet(
      name: "Reboot",
      command: SerialCommand(input: "reboot", format: .text, lineEnding: .crlf))
    let rebootID = try #require(relaunched.serialSnippets.last?.id)

    let reloaded = try makeWorkspace(defaults: defaults)
    #expect(reloaded.acceptDrop([projectDir]))
    #expect(reloaded.output.serialFormat == .text)
    #expect(reloaded.serialCommand.format == .text)
    #expect(reloaded.serialCommand.lineEnding == .crlf)
    #expect(reloaded.serialSnippets.contains(where: { $0.id == rebootID }))

    reloaded.removeSerialSnippet(rebootID)
    #expect(!reloaded.serialSnippets.contains(where: { $0.id == rebootID }))
  }

  private func usbPort(
    _ suffix: Int, registryID: UInt64, serialNumber: String? = nil, interface: UInt8? = 0
  ) -> SerialDevice {
    let label = "cu.usbmodem\(suffix)"
    return SerialDevice(
      id: "/dev/\(label)", label: label, registryID: registryID, isUSB: true,
      productName: "STM32 STLink",
      usbIdentity: serialNumber.map {
        .init(vendorID: 0x0483, productID: 0x3752, serialNumber: $0, interfaceNumber: interface)
      })
  }

  private func serialOpenError(_ code: Int32, message: String) -> NSError {
    NSError(
      domain: NSPOSIXErrorDomain, code: Int(code),
      userInfo: [NSLocalizedDescriptionKey: message])
  }

  @Test func matchingReconnectDeviceRequiresTheSameServiceOrUniqueUSBIdentity() {
    let original = usbPort(14201, registryID: 1, serialNumber: "A")
    let reenumerated = usbPort(14203, registryID: 2, serialNumber: "A")
    let differentInterface = usbPort(14204, registryID: 3, serialNumber: "A", interface: 1)
    let differentDeviceAtSamePath = usbPort(14201, registryID: 4, serialNumber: "B")
    let deviceWithNoIdentity = usbPort(14201, registryID: 5)
    let duplicateIdentity = usbPort(14205, registryID: 6, serialNumber: "A")

    #expect(Workspace.matchingReconnectDevice(for: original, in: [original]) == original)
    #expect(
      Workspace.matchingReconnectDevice(
        for: original, in: [differentDeviceAtSamePath, differentInterface, reenumerated])
        == reenumerated)
    #expect(
      Workspace.matchingReconnectDevice(
        for: original, in: [differentDeviceAtSamePath, differentInterface, deviceWithNoIdentity])
        == nil)
    #expect(
      Workspace.matchingReconnectDevice(for: original, in: [reenumerated, duplicateIdentity]) == nil
    )
    #expect(
      Workspace.matchingReconnectDevice(for: deviceWithNoIdentity, in: [differentDeviceAtSamePath])
        == nil)
  }

  @Test func listeningOnReplacementCancelsWaitingAndOpensOnTheFirstClick() async throws {
    let (defaults, suite) = try makeIsolatedDefaults()
    defer { defaults.removePersistentDomain(forName: suite) }
    let fixture = SerialFixture()
    let original = usbPort(14201, registryID: 1, serialNumber: "A")
    let replacement = usbPort(14201, registryID: 2, serialNumber: "B")
    fixture.devices = [original]
    let workspace = Workspace(
      preferences: defaults, discoverSerial: { fixture.devices }, discoverProbes: { [] },
      serialConnector: fixture.connect)
    workspace.refreshDevices()
    workspace.toggleSerial()
    #expect(workspace.serialConnected)

    fixture.devices = [replacement]
    let disconnect = try #require(fixture.disconnect)
    disconnect("Disconnected")
    try await waitFor { workspace.isWaitingSerialReconnect }
    #expect(workspace.isWaitingSerialReconnect)
    #expect(!workspace.serialConnected)
    #expect(fixture.openedDevice == original)

    workspace.selectDeviceAndMonitor(replacement)
    try await waitFor { workspace.serialConnected }
    #expect(workspace.serialConnected)
    #expect(!workspace.isWaitingSerialReconnect)
    #expect(fixture.openedDevice == replacement)
  }

  @Test func automaticReconnectionFindsTheOriginalDeviceAtItsNewPath() async throws {
    let (defaults, suite) = try makeIsolatedDefaults()
    defer { defaults.removePersistentDomain(forName: suite) }
    let fixture = SerialFixture()
    let original = usbPort(14201, registryID: 1, serialNumber: "A")
    let reenumerated = usbPort(14203, registryID: 2, serialNumber: "A")
    let bystander = usbPort(14204, registryID: 3, serialNumber: "B")
    fixture.devices = [original]
    let workspace = Workspace(
      preferences: defaults, discoverSerial: { fixture.devices }, discoverProbes: { [] },
      serialConnector: fixture.connect)
    workspace.refreshDevices()
    workspace.toggleSerial()

    fixture.devices = [bystander]
    let disconnect = try #require(fixture.disconnect)
    disconnect("Disconnected")
    try await waitFor { workspace.isWaitingSerialReconnect }
    #expect(workspace.serialPath == original.id)
    #expect(!workspace.serialConnected)
    #expect(fixture.openedDevice == original)

    fixture.devices = [bystander, reenumerated]
    workspace.refreshDevices()
    #expect(workspace.serialConnected)
    #expect(!workspace.isWaitingSerialReconnect)
    #expect(workspace.serialPath == reenumerated.id)
    #expect(fixture.openedDevice == reenumerated)
  }

  @Test(arguments: [EBUSY, ENODEV])
  func reconnectionWaitsForTransientPortErrorsAndStopsOnAccessDenied(_ transient: Int32)
    async throws
  {
    let (defaults, suite) = try makeIsolatedDefaults()
    defer { defaults.removePersistentDomain(forName: suite) }
    let fixture = SerialFixture()
    let original = usbPort(14201, registryID: 1, serialNumber: "A")
    let reenumerated = usbPort(14203, registryID: 2, serialNumber: "A")
    fixture.devices = [original]
    let workspace = Workspace(
      preferences: defaults, discoverSerial: { fixture.devices }, discoverProbes: { [] },
      serialConnector: fixture.connect)
    workspace.refreshDevices()
    workspace.toggleSerial()
    try #require(workspace.serialConnected)

    fixture.devices = []
    let disconnect = try #require(fixture.disconnect)
    disconnect("Disconnected")
    try await waitFor { workspace.isWaitingSerialReconnect }

    fixture.devices = [reenumerated]
    fixture.nextOpenError = serialOpenError(transient, message: "Port is not ready")
    workspace.refreshDevices()
    #expect(workspace.isWaitingSerialReconnect)
    #expect(!workspace.serialConnected)
    #expect(workspace.errorMessage == nil)

    let denied = serialOpenError(EACCES, message: "Permission to open port was denied")
    fixture.nextOpenError = denied
    workspace.refreshDevices()
    #expect(!workspace.isWaitingSerialReconnect)
    #expect(workspace.errorMessage == denied.localizedDescription)
    workspace.refreshDevices()
    #expect(!workspace.serialConnected)
    #expect(fixture.openedDevice == original)
  }

  @Test func postFlashMonitorWaitsForEnumerationAndRetriesABusyPort() throws {
    let (defaults, suite) = try makeIsolatedDefaults()
    defer { defaults.removePersistentDomain(forName: suite) }
    let fixture = SerialFixture()
    let device = usbPort(14201, registryID: 1)
    let workspace = Workspace(
      preferences: defaults, discoverSerial: { fixture.devices }, discoverProbes: { [] },
      serialConnector: fixture.connect)
    workspace.refreshDevices()
    workspace.autoReconnectSerial = false
    workspace.schedulePostFlashMonitor(resuming: nil)
    #expect(!workspace.serialConnected)

    fixture.devices = [device]
    fixture.nextOpenError = serialOpenError(EBUSY, message: "Port busy")
    workspace.refreshDevices()
    #expect(!workspace.serialConnected)

    workspace.refreshDevices()
    #expect(workspace.serialConnected)
    #expect(workspace.activePane == .serial)
    #expect(fixture.openedDevice == device)
  }

  @Test func postFlashMonitorRetriesWithoutAnotherHardwareNotification() async throws {
    let (defaults, suite) = try makeIsolatedDefaults()
    defer { defaults.removePersistentDomain(forName: suite) }
    let fixture = SerialFixture()
    let device = usbPort(14201, registryID: 1)
    fixture.devices = [device]
    let workspace = Workspace(
      preferences: defaults, discoverSerial: { fixture.devices }, discoverProbes: { [] },
      serialConnector: fixture.connect)
    workspace.refreshDevices()
    fixture.nextOpenError = serialOpenError(EBUSY, message: "Port busy")
    workspace.schedulePostFlashMonitor(resuming: nil)
    #expect(!workspace.serialConnected)

    try await waitFor { workspace.serialConnected }
    #expect(workspace.serialConnected)
    #expect(fixture.openedDevice == device)
  }

  @Test func postFlashMonitorReportsAccessDeniedAndStopsRetrying() throws {
    let (defaults, suite) = try makeIsolatedDefaults()
    defer { defaults.removePersistentDomain(forName: suite) }
    let fixture = SerialFixture()
    fixture.devices = [usbPort(14201, registryID: 1)]
    let workspace = Workspace(
      preferences: defaults, discoverSerial: { fixture.devices }, discoverProbes: { [] },
      serialConnector: fixture.connect)
    workspace.refreshDevices()
    let denied = serialOpenError(EACCES, message: "Permission to open port was denied")
    fixture.nextOpenError = denied
    workspace.schedulePostFlashMonitor(resuming: nil)
    #expect(workspace.errorMessage == denied.localizedDescription)
    workspace.refreshDevices()
    #expect(!workspace.serialConnected)
  }
}
