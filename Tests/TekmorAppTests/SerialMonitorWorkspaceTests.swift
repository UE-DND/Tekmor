import Foundation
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
    struct Connection: WorkspaceSerialConnection {
      let device: SerialDevice
      func send(_ bytes: Data) async throws {}
      func close() async {}
    }

    var devices: [SerialDevice] = []
    var attempts: [SerialDevice] = []
    var disconnect: ToolLog?
    var failNextOpen = false

    func connect(
      _ device: SerialDevice, _ settings: SerialSettings,
      _ receive: @escaping @Sendable (Data) -> Void, _ disconnected: @escaping ToolLog
    ) throws -> any WorkspaceSerialConnection {
      attempts.append(device)
      if failNextOpen {
        failNextOpen = false
        throw TekmorError("Port busy")
      }
      disconnect = disconnected
      return Connection(device: device)
    }
  }

  private func waitFor(
    _ condition: () -> Bool, sourceLocation: SourceLocation = #_sourceLocation
  ) async {
    let deadline = ContinuousClock.now + .seconds(2)
    while !condition(), .now < deadline {
      try? await Task.sleep(for: .milliseconds(10))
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
    await waitFor { workspace.isWaitingSerialReconnect }
    #expect(workspace.isWaitingSerialReconnect)
    #expect(!workspace.serialConnected)
    #expect(fixture.attempts == [original])

    workspace.selectDeviceAndMonitor(replacement)
    await waitFor { workspace.serialConnected }
    #expect(workspace.serialConnected)
    #expect(!workspace.isWaitingSerialReconnect)
    #expect(fixture.attempts == [original, replacement])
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
    await waitFor { workspace.isWaitingSerialReconnect }
    #expect(workspace.serialPath == original.id)
    #expect(fixture.attempts == [original])

    fixture.devices = [bystander, reenumerated]
    workspace.refreshDevices()
    #expect(workspace.serialConnected)
    #expect(!workspace.isWaitingSerialReconnect)
    #expect(workspace.serialPath == reenumerated.id)
    #expect(fixture.attempts == [original, reenumerated])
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
    #expect(fixture.attempts.isEmpty)

    fixture.devices = [device]
    fixture.failNextOpen = true
    workspace.refreshDevices()
    #expect(!workspace.serialConnected)
    #expect(fixture.attempts == [device])

    workspace.refreshDevices()
    #expect(workspace.serialConnected)
    #expect(workspace.activePane == .serial)
    #expect(fixture.attempts == [device, device])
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
    fixture.failNextOpen = true
    workspace.schedulePostFlashMonitor(resuming: nil)
    #expect(fixture.attempts == [device])

    await waitFor { workspace.serialConnected }
    #expect(workspace.serialConnected)
    #expect(fixture.attempts == [device, device])
  }
}
