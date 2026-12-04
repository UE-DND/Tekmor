import Foundation
import TekmorCore
import Testing

@testable import Tekmor

@MainActor
struct Milestone3And4WorkspaceTests {
  @Test func workspaceGuardsOptionBytesTargetsAndWaitsForDismissedReads() async throws {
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
    let workspace = Workspace(
      preferences: defaults,
      discoverSerial: { [] },
      discoverProbes: { [] },
      discoverDFU: { [dfuA, dfuB] })
    await workspace.refreshTools()
    try #require(workspace.programmerIssue == nil)

    workspace.applyDiscoveredHardware(devices: [], probes: [], dfuDevices: [dfuA, dfuB])
    #expect(!workspace.canInspectOptionBytes(for: .dfu(dfuA)))
    #expect(!workspace.canInspectOptionBytes)

    workspace.applyDiscoveredHardware(devices: [], probes: [], dfuDevices: [dfuUnique])
    #expect(workspace.canInspectOptionBytes(for: .dfu(dfuUnique)))
    #expect(workspace.canInspectOptionBytes)

    workspace.openOptionBytes(for: .dfu(dfuUnique))
    try #require(workspace.optionBytesSession != nil)
    workspace.optionBytesSession = nil
    #expect(!workspace.canStartAction)
    #expect(!workspace.canSelectMonitorPort)
    workspace.openOptionBytes(for: .dfu(dfuUnique))
    #expect(workspace.optionBytesSession == nil)

    let deadline = ContinuousClock.now + .seconds(2)
    while !workspace.canStartAction && .now < deadline {
      try await Task.sleep(for: .milliseconds(10))
    }
    #expect(workspace.canStartAction)
    #expect(workspace.canSelectMonitorPort)
  }

  private func makeSimpleHex(bytes: [UInt8]) -> String {
    let count = UInt8(bytes.count)
    let sum = bytes.reduce(Int(count)) { $0 + Int($1) }
    let checksum = UInt8((0x100 - (sum & 0xFF)) & 0xFF)
    let payload = bytes.map { String(format: "%02X", $0) }.joined()
    let dataRecord = String(format: ":%02X000000%@%02X", count, payload, checksum)
    return ":020000040800F2\n\(dataRecord)\n:00000001FF\n"
  }
}
