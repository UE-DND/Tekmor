import Foundation
import TekmorCore
import Testing

@testable import Tekmor

@MainActor
struct Milestone3And4WorkspaceTests {
  @Test func projectPreferencesPersistBuildTypeAndFlashOptions() throws {
    let suiteName = "app.tekmor.tests.\(UUID().uuidString)"
    let defaults = try #require(UserDefaults(suiteName: suiteName))
    defer { defaults.removePersistentDomain(forName: suiteName) }

    var configuration = ProjectConfiguration()
    configuration.flash = .dfu
    configuration.cmake.buildType = .release
    configuration.flashOptions = FlashOptions(
      swdMode: .underReset, swdFrequencyKHz: 480, uartBaudRate: 230400)

    let projectPath = "/tmp/TekmorPrefsTest"
    ProjectPreferences(configuration: configuration, monitorPort: nil, flashPort: nil)
      .save(for: projectPath, in: defaults)

    let loaded = try #require(ProjectPreferences.load(for: projectPath, from: defaults))
    #expect(loaded.configuration.flash == .dfu)
    #expect(loaded.configuration.cmake.buildType == .release)
    #expect(loaded.configuration.flashOptions.swdMode == .underReset)
    #expect(loaded.configuration.flashOptions.swdFrequencyKHz == 480)
    #expect(loaded.configuration.flashOptions.uartBaudRate == 230400)
  }

  @Test func workspaceSupportsDFUAutoSelectionFlashOptionsAndBuildType() throws {
    try #require(Workspace.isHostingAppTests)
    let suiteName = "app.tekmor.tests.\(UUID().uuidString)"
    let defaults = try #require(UserDefaults(suiteName: suiteName))
    defer { defaults.removePersistentDomain(forName: suiteName) }

    let dfu = DFUDevice(id: 90, label: "STM32 BOOTLOADER", serialNumber: "DFU90")
    let workspace = Workspace(
      preferences: defaults,
      discoverSerial: { [] },
      discoverProbes: { [] },
      discoverDFU: { [dfu] })

    workspace.applyDiscoveredHardware(devices: [], probes: [], dfuDevices: [dfu])
    #expect(workspace.configuration.flash == .dfu)
    #expect(workspace.flashDFU == dfu)
    #expect(workspace.dfuIssue == nil)
    #expect(workspace.connectedDeviceCount == 1)

    workspace.setBuildType(.minSizeRel)
    #expect(workspace.configuration.cmake.buildType == .minSizeRel)

    workspace.setSWDMode(.underReset)
    workspace.setSWDFrequencyKHz(950)
    workspace.setUARTFlashBaudRate(460800)
    #expect(workspace.configuration.flashOptions.swdMode == .underReset)
    #expect(workspace.configuration.flashOptions.swdFrequencyKHz == 950)
    #expect(workspace.configuration.flashOptions.uartBaudRate == 460800)

    workspace.hardwareConfirmation = Workspace.HardwareConfirmation(
      action: .erase, connection: nil)
    workspace.selectConfirmationTarget(.dfu(dfu))
    #expect(workspace.hardwareConfirmation?.connection == .dfu(dfu))
    #expect(workspace.configuration.flash == .dfu)
    #expect(workspace.selectedDFUID == dfu.id)
  }

  @Test func workspaceComputesFirmwareSizeDeltasAcrossConsecutiveBuilds() async throws {
    try #require(Workspace.isHostingAppTests)
    let suiteName = "app.tekmor.tests.\(UUID().uuidString)"
    let defaults = try #require(UserDefaults(suiteName: suiteName))
    defer { defaults.removePersistentDomain(forName: suiteName) }

    let dir = URL.temporaryDirectory.appendingPathComponent("TekmorDelta-\(UUID())")
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: dir) }
    try Data("cmake_minimum_required(VERSION 3.22)\nproject(Demo C)\n".utf8).write(
      to: dir.appendingPathComponent("CMakeLists.txt"))

    let workspace = Workspace(
      preferences: defaults, discoverSerial: { [] }, discoverProbes: { [] }, discoverDFU: { [] })
    try #require(workspace.acceptDrop([dir]))
    workspace.configuration.cmake.target = "App"

    let artifact = dir.appendingPathComponent("App.hex")
    func waitForByteCount(_ expected: Int) async throws {
      for _ in 0..<100 {
        if workspace.firmwareByteCount == expected { return }
        try await Task.sleep(for: .milliseconds(10))
      }
      Issue.record("Timed out waiting for firmwareByteCount == \(expected)")
    }

    try Data(makeSimpleHex(bytes: [1, 2, 3, 4]).utf8).write(to: artifact)
    workspace.receive(.builtArtifact(artifact, usage: nil))
    try await waitForByteCount(4)
    #expect(workspace.firmwareByteCount == 4)
    #expect(workspace.firmwareFlashDelta == nil)

    try Data(makeSimpleHex(bytes: [1, 2, 3, 4, 5, 6]).utf8).write(to: artifact)
    workspace.receive(.builtArtifact(artifact, usage: nil))
    try await waitForByteCount(6)
    #expect(workspace.firmwareByteCount == 6)
    #expect(workspace.firmwareFlashDelta == 2)
    #expect(workspace.formatSignedBytesDelta(2).hasPrefix("+"))

    try Data(makeSimpleHex(bytes: [1, 2]).utf8).write(to: artifact)
    workspace.receive(.builtArtifact(artifact, usage: nil))
    try await waitForByteCount(2)
    #expect(workspace.firmwareByteCount == 2)
    #expect(workspace.firmwareFlashDelta == -4)
    #expect(workspace.formatSignedBytesDelta(-4).hasPrefix("−"))
  }

  @Test func workspaceSortsProjectsByRecentlyOpenedAndDetectsMissingFolders() throws {
    try #require(Workspace.isHostingAppTests)
    let suiteName = "app.tekmor.tests.\(UUID().uuidString)"
    let defaults = try #require(UserDefaults(suiteName: suiteName))
    defer { defaults.removePersistentDomain(forName: suiteName) }

    let root = URL.temporaryDirectory.appendingPathComponent("TekmorSidebar-\(UUID())")
    let dirA = root.appendingPathComponent("Alpha")
    let dirB = root.appendingPathComponent("Beta")
    try FileManager.default.createDirectory(at: dirA, withIntermediateDirectories: true)
    try FileManager.default.createDirectory(at: dirB, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: root) }
    try Data("project(A C)\n".utf8).write(to: dirA.appendingPathComponent("CMakeLists.txt"))
    try Data("project(B C)\n".utf8).write(to: dirB.appendingPathComponent("CMakeLists.txt"))

    let workspace = Workspace(
      preferences: defaults, discoverSerial: { [] }, discoverProbes: { [] }, discoverDFU: { [] })
    try #require(workspace.acceptDrop([dirA]))
    try #require(workspace.acceptDrop([dirB]))

    // Re-open Alpha so Alpha becomes the most recently opened project.
    workspace.selectSidebarItem(.project(dirA.resolvingSymlinksInPath().standardizedFileURL.path))
    workspace.projectSortOrder = .recent
    #expect(workspace.displayedProjectFolders.first?.name == "Alpha")

    // Remove Beta from disk and verify existsOnDisk reflects it immediately.
    try FileManager.default.removeItem(at: dirB)
    let betaFolder = try #require(workspace.projectFolders.first { $0.name == "Beta" })
    #expect(!betaFolder.existsOnDisk)
  }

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

  private func makeSimpleHex(bytes: [UInt8]) -> String {
    let count = UInt8(bytes.count)
    let sum = bytes.reduce(Int(count)) { $0 + Int($1) }
    let checksum = UInt8((0x100 - (sum & 0xFF)) & 0xFF)
    let payload = bytes.map { String(format: "%02X", $0) }.joined()
    let dataRecord = String(format: ":%02X000000%@%02X", count, payload, checksum)
    return ":020000040800F2\n\(dataRecord)\n:00000001FF\n"
  }
}
