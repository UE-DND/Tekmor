import Foundation
import Observation
import TekmorCore

protocol WorkspaceSerialConnection: Sendable {
  func send(_ bytes: Data) async throws
  func close() async
}

extension SerialConnection: WorkspaceSerialConnection {}

/// Owns the active monitor port and coordinates asynchronous opens, reads, sends, and closes.
@MainActor @Observable
final class SerialMonitorSession {
  typealias Connector =
    @MainActor (SerialDevice, SerialSettings, @escaping @Sendable (Data) -> Void, @escaping ToolLog)
    throws -> any WorkspaceSerialConnection

  enum Event {
    case opened(SerialInbox)
    case received
    case closed
    case disconnected(SerialDevice, String)
  }

  private struct ActiveConnection {
    let id: UUID
    let device: SerialDevice
    let connection: any WorkspaceSerialConnection
    let settings: SerialSettings
    let onEvent: @MainActor (Event) -> Void
  }

  private struct ClosingConnection {
    let device: SerialDevice
    let task: Task<Void, Never>
  }

  private struct DeferredOpen {
    let id: UUID
    let device: SerialDevice
    let task: Task<Void, Never>
  }

  private let connector: Connector
  private var active: ActiveConnection?
  private var closing: [UUID: ClosingConnection] = [:]
  private var deferred: DeferredOpen?
  private var sendTask: Task<Void, Never>?

  var device: SerialDevice? { active?.device }
  var isConnected: Bool { active != nil }
  var isSending: Bool { sendTask != nil }
  var deferredDevice: SerialDevice? { deferred?.device }

  init(connector: @escaping Connector) {
    self.connector = connector
  }

  func open(
    _ device: SerialDevice, settings: SerialSettings,
    onEvent: @escaping @MainActor (Event) -> Void
  ) throws {
    guard active == nil, !isClosing(device) else { throw POSIXError(.EBUSY) }
    let id = UUID()
    let inbox = SerialInbox()
    let receive: @Sendable (Data) -> Void = { [weak self] bytes in
      guard inbox.append(bytes) else { return }
      Task { @MainActor in
        do {
          try await Task.sleep(for: .milliseconds(24))
        } catch {
          return
        }
        guard let self, let active = self.active, active.id == id else { return }
        active.onEvent(.received)
      }
    }
    let disconnected: ToolLog = { [weak self] message in
      Task { @MainActor in
        guard let self, let active = self.active, active.id == id else { return }
        self.close()
        active.onEvent(.disconnected(device, message))
      }
    }
    let connection = try connector(device, settings, receive, disconnected)
    active = ActiveConnection(
      id: id, device: device, connection: connection, settings: settings, onEvent: onEvent)
    cancelDeferredOpen()
    onEvent(.opened(inbox))
  }

  func close() {
    guard let active else { return }
    self.active = nil
    sendTask?.cancel()
    sendTask = nil

    let id = active.id
    let connection = active.connection
    let task = Task { [weak self] in
      await connection.close()
      self?.closing.removeValue(forKey: id)
    }
    closing[id] = ClosingConnection(device: active.device, task: task)
    active.onEvent(.closed)
  }

  func isClosing(_ device: SerialDevice) -> Bool {
    closing.values.contains { $0.device.isSamePort(as: device) }
  }

  func waitForClose(of device: SerialDevice) async {
    while let release = closing.values.first(where: { $0.device.isSamePort(as: device) }) {
      await release.task.value
    }
  }

  func closeForProgrammer(on device: SerialDevice) async -> (
    device: SerialDevice, settings: SerialSettings
  )? {
    if deferredDevice?.isSamePort(as: device) == true { cancelDeferredOpen() }
    let paused: (device: SerialDevice, settings: SerialSettings)?
    if let active, active.device.isSamePort(as: device) {
      paused = (active.device, active.settings)
      close()
    } else {
      paused = nil
    }
    await waitForClose(of: device)
    return paused
  }

  func deferOpen(
    for device: SerialDevice, waitingFor prerequisite: Task<Void, Never>? = nil,
    open: @escaping @MainActor () -> Void
  ) {
    cancelDeferredOpen()
    let id = UUID()
    let task = Task { [weak self] in
      await prerequisite?.value
      guard let self, !Task.isCancelled else { return }
      await self.waitForClose(of: device)
      guard !Task.isCancelled, self.deferred?.id == id else { return }
      self.deferred = nil
      open()
    }
    deferred = DeferredOpen(id: id, device: device, task: task)
  }

  func cancelDeferredOpen() {
    deferred?.task.cancel()
    deferred = nil
  }

  /// Sends `bytes` over the active monitor connection.
  ///
  /// Returns `false` without invoking `completion` if no connection is active or a send is already in
  /// flight. Otherwise, `completion` runs with the send result and whether this connection still owns
  /// the monitor.
  @discardableResult
  func send(
    _ bytes: Data, completion: @escaping @MainActor (Result<Void, any Error>, Bool) -> Void
  ) -> Bool {
    guard let active, sendTask == nil else { return false }
    let id = active.id
    let connection = active.connection
    sendTask = Task { [weak self] in
      let result: Result<Void, any Error>
      do {
        try await connection.send(bytes)
        result = .success(())
      } catch {
        result = .failure(error)
      }
      guard let self else { return }
      let isCurrent = self.active?.id == id
      if isCurrent { self.sendTask = nil }
      completion(result, isCurrent)
    }
    return true
  }
}
