import Foundation
import TekmorCore
import Testing

@testable import Tekmor

@MainActor
struct DFUTargetWorkspaceTests {
  @Test func autoSelectsASingleDFUTargetAndSupportsConfirmation() throws {
    let fixture = try Fixture()
    defer { fixture.remove() }

    let dfu = DFUDevice(id: 90, label: "STM32 BOOTLOADER", serialNumber: "DFU90")
    let workspace = fixture.workspace(discoverDFU: { [dfu] })

    workspace.applyDiscoveredHardware(devices: [], probes: [], dfuDevices: [dfu])
    #expect(workspace.configuration.flash == .dfu)
    #expect(workspace.flashDFU == dfu)
    #expect(workspace.dfuIssue == nil)
    #expect(workspace.connectedDeviceCount == 1)

    workspace.hardwareConfirmation = Workspace.HardwareConfirmation(
      action: .erase, connection: nil)
    workspace.selectConfirmationTarget(.dfu(dfu))
    #expect(workspace.hardwareConfirmation?.connection == .dfu(dfu))
    #expect(workspace.configuration.flash == .dfu)
    #expect(workspace.selectedDFUID == dfu.id)
  }

  @Test func restoresTheProjectDFUTargetBySerialNumber() throws {
    let fixture = try Fixture()
    defer { fixture.remove() }
    let firstProject = try fixture.makeProject("First")
    let secondProject = try fixture.makeProject("Second")
    let first = DFUDevice(id: 1, label: "STM32 DFU", serialNumber: "SERIAL1")
    let second = DFUDevice(id: 2, label: "STM32 DFU", serialNumber: "SERIAL2")
    let reconnected = DFUDevice(id: 3, label: "STM32 DFU", serialNumber: first.serialNumber)
    var devices = [first, second]
    let workspace = fixture.workspace(discoverDFU: { devices })

    try #require(workspace.acceptDrop([firstProject]))
    workspace.useDFUForFlashing(first)
    try #require(workspace.flashDFU == first)

    try #require(workspace.acceptDrop([secondProject]))
    workspace.useDFUForFlashing(second)
    try #require(workspace.flashDFU == second)

    devices = [reconnected, second]
    workspace.selectSidebarItem(.project(firstProject.path))
    #expect(workspace.flashDFU == reconnected)
    #expect(workspace.configuration.flash == .dfu)

    devices = [second]
    workspace.refreshDevices()
    #expect(workspace.flashDFU == nil)
    #expect(workspace.dfuIssue != nil)

    devices = [reconnected, second]
    let relaunched = fixture.workspace(discoverDFU: { devices })
    try #require(relaunched.acceptDrop([firstProject]))
    #expect(relaunched.flashDFU == reconnected)
    try #require(relaunched.acceptDrop([secondProject]))
    #expect(relaunched.flashDFU == second)
  }

  @Test(arguments: ["SERIAL1", "SERIAL2"])
  func programmerActionRejectsAReplacedDFUTargetDuringVerification(
    replacementSerialNumber: String
  ) async throws {
    let fixture = try Fixture()
    defer { fixture.remove() }
    try fixture.installMockProgrammer()
    let first = DFUDevice(id: 1, label: "STM32 DFU", serialNumber: "SERIAL1")
    let second = DFUDevice(id: 2, label: "STM32 DFU", serialNumber: replacementSerialNumber)
    var devices = [first]
    let workspace = fixture.workspace(discoverDFU: { devices })
    await workspace.refreshTools()
    workspace.refreshDevices()
    try #require(workspace.canDumpFlash)

    let destination = fixture.directory.appendingPathComponent("backup.bin")
    workspace.start(.dumpFlash(destination))
    try #require(workspace.running)
    devices = [second]

    let deadline = ContinuousClock.now + .seconds(4)
    while workspace.running, ContinuousClock.now < deadline {
      try await Task.sleep(for: .milliseconds(10))
    }
    try #require(!workspace.running)
    let changed = workspace.l10n.tr(
      .init(
        "error.confirmedTargetChanged",
        defaultValue: "The selected target changed or disconnected."))
    #expect(workspace.errorMessage == changed)
    #expect(workspace.flashDFU == second)
    #expect(!FileManager.default.fileExists(atPath: destination.path))

    workspace.start(.dumpFlash(destination), targetConnection: .dfu(first))
    #expect(!workspace.running)
    #expect(workspace.errorMessage == changed)
  }

  @Test func switchingProjectsCancelsListenRequestWaitingForChipRead() async throws {
    let fixture = try Fixture()
    defer { fixture.remove() }
    try fixture.installMockProgrammer()
    let firstProject = try fixture.makeProject("First")
    let secondProject = try fixture.makeProject("Second")
    let port = SerialDevice(
      id: "/dev/cu.test", label: "Test", registryID: 1, isUSB: true)
    let dfu = DFUDevice(id: 2, label: "STM32 DFU", serialNumber: "SERIAL2")
    let workspace = Workspace(
      preferences: fixture.defaults, discoverSerial: { [port] }, discoverProbes: { [] },
      discoverDFU: { [] },
      serialConnector: { device, _, _, _ in TestSerialConnection(device: device) })

    await workspace.refreshTools()
    try #require(workspace.acceptDrop([firstProject]))
    try #require(workspace.selectedSerial == port)
    workspace.applyDiscoveredHardware(
      devices: [port], probes: [], dfuDevices: [dfu], autoSelect: false)
    try #require(workspace.chipReadings[dfu.id] == .reading)

    workspace.toggleSerial()
    try #require(!workspace.serialConnected)
    try #require(workspace.acceptDrop([secondProject]))
    try #require(workspace.selectedSerial == port)

    let deadline = ContinuousClock.now + .seconds(2)
    while !workspace.canReadChip(.dfu(dfu)), ContinuousClock.now < deadline {
      try await Task.sleep(for: .milliseconds(10))
    }
    try #require(workspace.canReadChip(.dfu(dfu)))
    try await Task.sleep(for: .milliseconds(50))
    #expect(!workspace.serialConnected)

    workspace.toggleSerial()
    #expect(workspace.serialConnected)
  }

  private struct TestSerialConnection: WorkspaceSerialConnection {
    let device: SerialDevice

    func send(_ bytes: Data) async throws {}
    func close() async {}
  }

  @MainActor
  private struct Fixture {
    let directory: URL
    let suiteName = "app.tekmor.tests.\(UUID())"
    let defaults: UserDefaults

    init() throws {
      try #require(Workspace.isHostingAppTests)
      defaults = try #require(UserDefaults(suiteName: suiteName))
      let temporary = URL.temporaryDirectory.resolvingSymlinksInPath()
      directory = temporary.appendingPathComponent("TekmorDFUTarget-\(UUID())")
      try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: false)
      defaults.set(directory.path, forKey: "toolDirectory")
    }

    func makeProject(_ name: String) throws -> URL {
      let project = directory.appendingPathComponent(name, isDirectory: true)
      try FileManager.default.createDirectory(at: project, withIntermediateDirectories: false)
      try Data("project(\(name) C)\n".utf8).write(
        to: project.appendingPathComponent("CMakeLists.txt"))
      return project
    }

    func workspace(discoverDFU: @escaping () -> [DFUDevice]) -> Workspace {
      Workspace(
        preferences: defaults, discoverSerial: { [] }, discoverProbes: { [] },
        discoverDFU: discoverDFU)
    }

    func installMockProgrammer() throws {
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
    }

    func remove() {
      defaults.removePersistentDomain(forName: suiteName)
      try? FileManager.default.removeItem(at: directory)
    }
  }
}
