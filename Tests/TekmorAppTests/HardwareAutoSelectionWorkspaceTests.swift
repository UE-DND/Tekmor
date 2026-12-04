import Foundation
import TekmorCore
import Testing

@testable import Tekmor

@MainActor
struct HardwareAutoSelectionWorkspaceTests {
  private func makeWorkspace(
    defaults: UserDefaults,
    devices: @escaping () -> [SerialDevice] = { [] },
    probes: @escaping () -> [STLinkProbe] = { [] }
  ) throws -> Workspace {
    try #require(Workspace.isHostingAppTests)
    return Workspace(preferences: defaults, discoverSerial: devices, discoverProbes: probes)
  }

  private func makeIsolatedDefaults() throws -> (defaults: UserDefaults, suiteName: String) {
    let suiteName = "app.tekmor.tests.\(UUID().uuidString)"
    let defaults = try #require(UserDefaults(suiteName: suiteName))
    defaults.removePersistentDomain(forName: suiteName)
    return (defaults, suiteName)
  }

  private func makeProjectDirectory() throws -> URL {
    let directory = FileManager.default.temporaryDirectory
      .appendingPathComponent("TekmorWorkspaceTests-\(UUID().uuidString)", isDirectory: true)
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: false)
    try "cmake_minimum_required(VERSION 3.22)\nproject(Demo C)\n".write(
      to: directory.appendingPathComponent("CMakeLists.txt"), atomically: true, encoding: .utf8)
    return directory
  }

  @Test func workspaceAutoSelectsSerialPortAndFlashMethodAndRespectsManualOverrides() throws {
    let (defaults, suite) = try makeIsolatedDefaults()
    defer { defaults.removePersistentDomain(forName: suite) }

    let ch340 = SerialDevice(
      id: "/dev/cu.usbserial-3110", label: "cu.usbserial-3110", registryID: 10, isUSB: true)
    let probe = STLinkProbe(id: 20, label: "STM32 STLink", serialNumber: "ST123")

    let workspace = try makeWorkspace(defaults: defaults)
    workspace.configuration.flash = .swd

    // Sole USB serial device -> selects UART + monitor/flash port.
    workspace.applyDiscoveredHardware(devices: [ch340], probes: [])
    #expect(workspace.configuration.flash == .uart)
    #expect(workspace.serialPath == ch340.id)
    #expect(workspace.flashSerialPath == ch340.id)

    // Plugging in ST-LINK alongside USB serial -> switches flash to SWD while keeping monitor port.
    workspace.applyDiscoveredHardware(devices: [ch340], probes: [probe])
    #expect(workspace.configuration.flash == .swd)
    #expect(workspace.selectedProbeID == probe.id)
    #expect(workspace.serialPath == ch340.id)
    #expect(workspace.flashSerialPath == ch340.id)

    // Manually switching back to UART and clearing monitor port sticks across repeated polls.
    workspace.setFlashMethod(.uart)
    workspace.setSerialPath(nil)
    workspace.applyDiscoveredHardware(devices: [ch340], probes: [probe])
    #expect(workspace.configuration.flash == .uart)
    #expect(workspace.serialPath == nil)

    // Removing the USB serial port while ST-LINK stays connected flips back to SWD.
    workspace.applyDiscoveredHardware(devices: [], probes: [probe])
    #expect(workspace.configuration.flash == .swd)
  }

  @Test func workspaceBlocksAutoSelectionDuringHardwareConfirmationAndVerificationScans() throws {
    let (defaults, suite) = try makeIsolatedDefaults()
    defer { defaults.removePersistentDomain(forName: suite) }

    let ch340 = SerialDevice(
      id: "/dev/cu.usbserial-3110", label: "cu.usbserial-3110", registryID: 10, isUSB: true)
    let probe = STLinkProbe(id: 20, label: "STM32 STLink", serialNumber: "ST123")

    let workspace = try makeWorkspace(defaults: defaults)
    workspace.applyDiscoveredHardware(devices: [ch340], probes: [])
    #expect(workspace.configuration.flash == .uart)

    // Verification scans (`autoSelect: false`) never mutate selections.
    workspace.applyDiscoveredHardware(devices: [ch340], probes: [probe], autoSelect: false)
    #expect(workspace.configuration.flash == .uart)
    #expect(workspace.selectedProbeID == nil)

    // Open hardware confirmation sheet while ST-LINK appears: target must not change silently.
    workspace.hardwareConfirmation = Workspace.HardwareConfirmation(
      action: .erase, connection: .uart(ch340))
    workspace.applyDiscoveredHardware(devices: [ch340], probes: [probe])
    #expect(workspace.configuration.flash == .uart)
    #expect(workspace.selectedProbeID == nil)

    // Dismissing confirmation lets the next scan pick up the ST-LINK immediately.
    workspace.hardwareConfirmation = nil
    workspace.applyDiscoveredHardware(devices: [ch340], probes: [probe])
    #expect(workspace.configuration.flash == .swd)
    #expect(workspace.selectedProbeID == probe.id)
  }

  @Test func loadingProjectResetsOverridesAndReplacesStaleSavedSerialPort() throws {
    let (defaults, suite) = try makeIsolatedDefaults()
    defer { defaults.removePersistentDomain(forName: suite) }

    let projectDir = try makeProjectDirectory()
    defer { try? FileManager.default.removeItem(at: projectDir) }
    let projectPath = projectDir.resolvingSymlinksInPath().standardizedFileURL.path

    var savedConfig = ProjectConfiguration()
    savedConfig.flash = .uart
    ProjectPreferences(
      configuration: savedConfig, monitorPort: "/dev/cu.usbserial-OLD",
      flashPort: "/dev/cu.usbserial-OLD"
    ).save(for: projectPath, in: defaults)

    let vcp = SerialDevice(
      id: "/dev/cu.usbmodem14203", label: "cu.usbmodem14203", registryID: 30, isUSB: true)
    let probe = STLinkProbe(id: 40, label: "STM32 STLink", serialNumber: "ST999")

    let workspace = try makeWorkspace(
      defaults: defaults, devices: { [vcp] }, probes: { [probe] })
    workspace.refreshDevices()
    workspace.setFlashMethod(.uart)
    #expect(workspace.configuration.flash == .uart)

    // Opening the project resets previous overrides, replaces stale saved ports, and picks SWD.
    #expect(workspace.acceptDrop([projectDir]))
    #expect(workspace.configuration.flash == .swd)
    #expect(workspace.selectedProbeID == probe.id)
    #expect(workspace.serialPath == vcp.id)
    #expect(workspace.flashSerialPath == vcp.id)

    let persisted = ProjectPreferences.load(for: projectPath, from: defaults)
    #expect(persisted?.configuration.flash == .swd)
    #expect(persisted?.monitorPort == vcp.id)
    #expect(persisted?.flashPort == vcp.id)
  }
}
