import Foundation
import TekmorCore
import Testing

@testable import Tekmor

@MainActor
struct FlashSafetyWorkspaceTests {
  @Test func standaloneReflashRequiresFreshTargetConfirmationAndKeepsBINAddress() async throws {
    let fixture = try Fixture()
    defer { fixture.remove() }
    let workspace = fixture.workspace
    await workspace.refreshTools()
    try #require(workspace.programmerIssue == nil)

    let firmware = fixture.directory.appendingPathComponent("firmware.bin")
    try Data([1, 2, 3, 4]).write(to: firmware)
    let first = SerialDevice(id: "/dev/cu.first", label: "First", registryID: 1, isUSB: true)
    let second = SerialDevice(id: "/dev/cu.second", label: "Second", registryID: 2, isUSB: true)
    workspace.applyDiscoveredHardware(devices: [first], probes: [])
    try #require(workspace.acceptDrop([firmware]))
    let firstConfirmation = try #require(workspace.hardwareConfirmation)
    #expect(firstConfirmation.connection == .uart(first))
    #expect(firstConfirmation.initialAddress == nil)
    workspace.hardwareConfirmation = nil

    let address: UInt64 = 0x0800_4000
    workspace.receive(.selectedImage(firmware, address: address, standalone: true))
    workspace.applyDiscoveredHardware(devices: [second], probes: [])
    workspace.start(.flash(firmware, address: address, standalone: true))
    #expect(!workspace.running)
    workspace.flashLastArtifact()

    let reflash = try #require(workspace.hardwareConfirmation)
    #expect(reflash.id != firstConfirmation.id)
    #expect(reflash.connection == .uart(second))
    #expect(reflash.binary)
    #expect(reflash.initialAddress == address)
    #expect(!workspace.running)
  }

  @Test func invalidMCUDraftBlocksProjectHardwareActionsUntilCorrected() async throws {
    let fixture = try Fixture()
    defer { fixture.remove() }
    let workspace = fixture.workspace
    await workspace.refreshTools()
    try #require(workspace.programmerIssue == nil)

    try Data("cmake_minimum_required(VERSION 3.22)\nproject(Demo C)\n".utf8).write(
      to: fixture.directory.appendingPathComponent("CMakeLists.txt"))
    try #require(workspace.acceptDrop([fixture.directory]))
    let port = SerialDevice(id: "/dev/cu.target", label: "Target", registryID: 1, isUSB: true)
    workspace.applyDiscoveredHardware(devices: [port], probes: [])
    let firmware = fixture.directory.appendingPathComponent("firmware.elf")
    workspace.receive(.builtArtifact(firmware, usage: nil))
    try #require(workspace.canFlashLastArtifact)
    try #require(workspace.canEraseFlash)

    workspace.setExpectedMCUDraft("STM32F407-VG")
    #expect(workspace.configuration.mcu == nil)
    #expect(workspace.expectedMCUIssue != nil)
    #expect(!workspace.canFlashLastArtifact)
    #expect(!workspace.canEraseFlash)
    workspace.start(.flash(firmware, address: nil, standalone: false))
    #expect(!workspace.running)

    workspace.setExpectedMCUDraft(" stm32f407vg ")
    #expect(workspace.expectedMCUIssue == nil)
    #expect(workspace.configuration.mcu == "STM32F407VG")
    #expect(workspace.canFlashLastArtifact)
    #expect(workspace.canEraseFlash)
  }

  @MainActor
  private struct Fixture {
    let directory = URL.temporaryDirectory.appendingPathComponent("TekmorFlashSafety-\(UUID())")
    let suiteName = "app.tekmor.tests.\(UUID())"
    let defaults: UserDefaults
    let workspace: Workspace

    init() throws {
      try #require(Workspace.isHostingAppTests)
      defaults = try #require(UserDefaults(suiteName: suiteName))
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
      workspace = Workspace(preferences: defaults, discoverSerial: { [] }, discoverProbes: { [] })
    }

    func remove() {
      defaults.removePersistentDomain(forName: suiteName)
      try? FileManager.default.removeItem(at: directory)
    }
  }
}
