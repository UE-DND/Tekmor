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

  private func waitFor(_ condition: () -> Bool) async {
    let deadline = ContinuousClock.now + .seconds(2)
    while !condition(), .now < deadline {
      try? await Task.sleep(for: .milliseconds(10))
    }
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
}
