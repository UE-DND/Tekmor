import Foundation
import TekmorCore
import Testing

@testable import Tekmor

@MainActor
struct OptionBytesWorkspaceTests {
  @Test func workspaceGuardsOptionBytesTargetsAndWaitsForUARTReleaseAfterDismissal() async throws {
    try #require(Workspace.isHostingAppTests)
    let directory = URL.temporaryDirectory.appendingPathComponent("TekmorOBTest-\(UUID())")
    let suiteName = "app.tekmor.tests.\(UUID().uuidString)"
    let defaults = try #require(UserDefaults(suiteName: suiteName))
    defer {
      defaults.removePersistentDomain(forName: suiteName)
      try? FileManager.default.removeItem(at: directory)
    }

    defaults.set(directory.path, forKey: "toolDirectory")
    let executable = CubeInstallation(directory: directory).executable
    let bin = executable.deletingLastPathComponent()
    try FileManager.default.createDirectory(at: bin, withIntermediateDirectories: true)
    try Data(CubeInstallation.sha256.utf8).write(
      to: bin.deletingLastPathComponent().appendingPathComponent(".tekmor.sha256"))
    let script = """
      #!/bin/sh
      case "$*" in
        '--version') printf '%s\\n' 'Mock CubeCLI' ;;
        '--json bundle list') printf '%s\\n' '[{"path":"/usr/bin","details":{"name":"programmer","version":"1.0","platform":"all"}}]' ;;
        '--json --resolve programmer') printf '%s\\n' '{"command":["/usr/bin/true"]}' ;;
        *) exit 1 ;;
      esac
      """
    try Data(script.utf8).write(to: executable)
    try FileManager.default.setAttributes(
      [.posixPermissions: 0o755], ofItemAtPath: executable.path)

    let dfuA = DFUDevice(id: 1, label: "STM32 DFU", serialNumber: nil)
    let dfuB = DFUDevice(id: 2, label: "STM32 DFU", serialNumber: nil)
    let dfuUnique = DFUDevice(id: 3, label: "STM32 DFU", serialNumber: "DFU333")
    let serial = SerialDevice(
      id: "/dev/cu.option-bytes", label: "Test UART", registryID: 4, isUSB: true)
    let serialClose = AsyncStream<Void>.makeStream()
    defer { serialClose.continuation.finish() }
    var openedPorts: [SerialDevice] = []
    let workspace = Workspace(
      preferences: defaults,
      discoverSerial: { [serial] },
      discoverProbes: { [] },
      discoverDFU: { [dfuA, dfuB] },
      serialConnector: { device, _, _, _ in
        openedPorts.append(device)
        return ClosingSerialConnection(device: device, closeGate: serialClose.stream)
      })
    await workspace.refreshTools()
    try #require(workspace.programmerIssue == nil)

    workspace.applyDiscoveredHardware(devices: [serial], probes: [], dfuDevices: [dfuA, dfuB])
    #expect(!workspace.canInspectOptionBytes(for: .dfu(dfuA)))
    #expect(!workspace.canInspectOptionBytes)

    workspace.applyDiscoveredHardware(devices: [serial], probes: [], dfuDevices: [dfuUnique])
    #expect(workspace.canInspectOptionBytes(for: .dfu(dfuUnique)))
    #expect(workspace.canInspectOptionBytes)

    func waitForSerialConnection(_ connected: Bool) async throws {
      let deadline = ContinuousClock.now + .seconds(2)
      while workspace.serialConnected != connected && .now < deadline {
        try await Task.sleep(for: .milliseconds(10))
      }
      try #require(workspace.serialConnected == connected)
    }

    workspace.setSerialPath(serial.id)
    workspace.toggleSerial()
    try await waitForSerialConnection(true)
    workspace.openOptionBytes(for: .uart(serial))
    try #require(workspace.optionBytesSession != nil)
    try await waitForSerialConnection(false)

    workspace.optionBytesSession = nil
    #expect(!workspace.canStartAction)
    #expect(!workspace.canSelectMonitorPort)
    workspace.openOptionBytes(for: .uart(serial))
    #expect(workspace.optionBytesSession == nil)
    #expect(openedPorts == [serial])

    serialClose.continuation.finish()
    let deadline = ContinuousClock.now + .seconds(2)
    while !workspace.canStartAction && .now < deadline {
      try await Task.sleep(for: .milliseconds(10))
    }
    #expect(workspace.canStartAction)
    #expect(workspace.canSelectMonitorPort)
    #expect(workspace.serialConnected)
    #expect(workspace.optionBytesSession == nil)
    #expect(openedPorts == [serial, serial])
  }

  private struct ClosingSerialConnection: WorkspaceSerialConnection {
    let device: SerialDevice
    let closeGate: AsyncStream<Void>

    func send(_ bytes: Data) async throws {}

    func close() async {
      var iterator = closeGate.makeAsyncIterator()
      _ = await iterator.next()
    }
  }
}
