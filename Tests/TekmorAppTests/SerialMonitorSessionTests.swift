import Foundation
import TekmorCore
import Testing

@testable import Tekmor

@MainActor
struct SerialMonitorSessionTests {
  @Test func onlyTheLatestDeferredOpenRunsAfterThePortCloses() async throws {
    let fixture = Fixture()
    let monitor = SerialMonitorSession(connector: fixture.connect)
    let device = fixture.device
    try monitor.open(device, settings: SerialSettings()) { _ in }
    monitor.close()

    var completedRequests: [Int] = []
    monitor.deferOpen(for: device) { completedRequests.append(1) }
    await Task.yield()
    monitor.deferOpen(for: device) { completedRequests.append(2) }

    #expect(monitor.isClosing(device))
    #expect(monitor.deferredDevice == device)
    #expect(completedRequests.isEmpty)
    await fixture.closeGate.release()
    try await waitFor { !completedRequests.isEmpty }

    #expect(completedRequests == [2])
    #expect(monitor.deferredDevice == nil)
    #expect(!monitor.isClosing(device))
  }

  @Test func programmerHandoffWaitsForCloseAndReturnsTheSettingsInUse() async throws {
    let fixture = Fixture()
    let monitor = SerialMonitorSession(connector: fixture.connect)
    var settings = SerialSettings()
    settings.baud = 9600
    try monitor.open(fixture.device, settings: settings) { _ in }

    var completed = false
    let handoff = Task {
      let paused = await monitor.closeForProgrammer(on: fixture.device)
      completed = true
      return paused
    }
    try await waitFor { monitor.isClosing(fixture.device) }

    #expect(!completed)
    #expect(!monitor.isConnected)
    #expect(monitor.isClosing(fixture.device))
    await fixture.closeGate.release()
    let paused = await handoff.value

    #expect(paused?.device == fixture.device)
    #expect(paused?.settings == settings)
    #expect(!monitor.isClosing(fixture.device))
  }

  @Test func callbacksFromAClosedConnectionCannotAffectTheCurrentMonitor() async throws {
    let fixture = Fixture()
    let monitor = SerialMonitorSession(connector: fixture.connect)
    var oldReceives = 0
    var oldDisconnects = 0
    try monitor.open(fixture.device, settings: SerialSettings()) { event in
      if case .received = event { oldReceives += 1 }
      if case .disconnected = event { oldDisconnects += 1 }
    }
    let oldReceive = try #require(fixture.receive)
    let oldDisconnect = try #require(fixture.disconnect)
    monitor.close()

    let replacement = SerialDevice(id: "/dev/cu.replacement", label: "Replacement", registryID: 2)
    var replacementReceives = 0
    try monitor.open(replacement, settings: SerialSettings()) { event in
      if case .received = event { replacementReceives += 1 }
    }
    let replacementReceive = try #require(fixture.receive)

    oldReceive(Data([1]))
    oldDisconnect("Disconnected")
    replacementReceive(Data([2]))
    try await waitFor { replacementReceives == 1 }

    #expect(oldReceives == 0)
    #expect(oldDisconnects == 0)
    #expect(replacementReceives == 1)
    #expect(monitor.device == replacement)
    monitor.close()
    let rejectedWhileClosed = monitor.send(Data([3])) { _, _ in
      Issue.record("Closed monitor must not invoke send completion.")
    }
    #expect(!rejectedWhileClosed)
    await fixture.closeGate.release()
    await monitor.waitForClose(of: fixture.device)
    await monitor.waitForClose(of: replacement)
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
        "Timed out waiting for serial session condition.", sourceLocation: sourceLocation)
    }
  }

  @MainActor
  private final class Fixture {
    let device = SerialDevice(id: "/dev/cu.test", label: "Test", registryID: 1)
    let closeGate = CloseGate()
    private(set) var receive: (@Sendable (Data) -> Void)?
    private(set) var disconnect: ToolLog?

    func connect(
      _ device: SerialDevice, _ settings: SerialSettings,
      _ receive: @escaping @Sendable (Data) -> Void, _ disconnected: @escaping ToolLog
    ) -> any WorkspaceSerialConnection {
      self.receive = receive
      disconnect = disconnected
      return SerialMonitorTestConnection { [closeGate] in await closeGate.wait() }
    }
  }

  private actor CloseGate {
    private var released = false
    private var waiters: [CheckedContinuation<Void, Never>] = []

    func wait() async {
      if released { return }
      await withCheckedContinuation { waiters.append($0) }
    }

    func release() {
      released = true
      for waiter in waiters { waiter.resume() }
      waiters.removeAll()
    }
  }
}

struct SerialMonitorTestConnection: WorkspaceSerialConnection {
  let onClose: @Sendable () async -> Void

  init(onClose: @escaping @Sendable () async -> Void = {}) {
    self.onClose = onClose
  }

  func send(_ bytes: Data) async throws {}
  func close() async { await onClose() }
}
