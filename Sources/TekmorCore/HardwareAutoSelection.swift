import Foundation

/// Resolves automatic serial port, ST-LINK probe, USB DFU device, and flash method selections as
/// hardware connects or disconnects, while respecting explicit user overrides until relevant
/// hardware changes.
public struct HardwareAutoSelection: Sendable {
  /// The current user-facing hardware selections managed by the workspace.
  public struct State: Equatable, Sendable {
    public var flashMethod: FlashMethod
    public var monitorPort: String?
    public var flashPort: String?
    public var selectedProbeID: UInt64?
    public var selectedDFUID: UInt64?

    /// Creates a hardware selection state snapshot.
    public init(
      flashMethod: FlashMethod, monitorPort: String?, flashPort: String?, selectedProbeID: UInt64?,
      selectedDFUID: UInt64? = nil
    ) {
      self.flashMethod = flashMethod
      self.monitorPort = monitorPort
      self.flashPort = flashPort
      self.selectedProbeID = selectedProbeID
      self.selectedDFUID = selectedDFUID
    }
  }

  /// Controls which selection domains may be updated automatically on a given scan.
  public struct Scope: OptionSet, Sendable {
    public let rawValue: Int

    /// Creates a scope option set from a raw bitmask.
    public init(rawValue: Int) {
      self.rawValue = rawValue
    }

    /// Allows updating the serial monitor listening port.
    public static let monitor = Self(rawValue: 1 << 0)
    /// Allows updating flash method, UART flash port, and ST-LINK probe selection.
    public static let flash = Self(rawValue: 1 << 1)
    /// Allows updating all hardware selections.
    public static let all: Self = [.monitor, .flash]
  }

  private struct SerialBaseline: Sendable {
    var devicePaths: Set<String>
    var usbRegistryIDs: Set<UInt64>
  }

  private struct FlashBaseline: Sendable {
    var devicePaths: Set<String>
    var usbRegistryIDs: Set<UInt64>
    var probeIDs: Set<UInt64>
    var dfuIDs: Set<UInt64>
  }

  private enum FlashMethodPreference: Equatable, Sendable {
    case manual(FlashMethod)
    case saved(FlashMethod)
  }

  private var monitorBaseline: SerialBaseline?
  private var flashBaseline: FlashBaseline?
  private var suppressMonitorAutoSelect = false
  private var suppressFlashPortAutoSelect = false
  private var flashMethodPreference: FlashMethodPreference?

  /// Creates an empty hardware auto-selection tracker.
  public init() {}

  /// Clears user overrides when switching project contexts while preserving the connected-device
  /// baseline so already-connected devices are not misclassified as newly plugged in.
  ///
  /// When `preservingFlashMethod` is non-nil (for example, loaded from a project's saved
  /// preferences), that method is kept as long as compatible hardware is connected and no new
  /// opposing hardware is plugged in.
  public mutating func resetOverrides(preservingFlashMethod: FlashMethod? = nil) {
    suppressMonitorAutoSelect = false
    suppressFlashPortAutoSelect = false
    flashMethodPreference = preservingFlashMethod.map(FlashMethodPreference.saved)
  }

  /// Records an explicit user choice for the serial monitor port (`nil` means "No Port Selected").
  public mutating func recordManualMonitorPort(_ path: String?) {
    suppressMonitorAutoSelect = path == nil
  }

  /// Records an explicit user choice for the UART flash port (`nil` means "No Port Selected").
  public mutating func recordManualFlashPort(_ path: String?) {
    suppressFlashPortAutoSelect = path == nil
  }

  /// Records an explicit user choice for the flash method.
  public mutating func recordManualFlashMethod(_ method: FlashMethod) {
    flashMethodPreference = .manual(method)
  }

  /// Computes updated hardware selections from the latest device scan.
  ///
  /// - Parameters:
  ///   - state: Current workspace selection state.
  ///   - devices: Currently connected serial devices.
  ///   - probes: Currently connected ST-LINK probes.
  ///   - scope: Which selection domains are permitted to change on this scan.
  ///   - monitorConnected: Whether the serial monitor is currently listening on `state.monitorPort`.
  /// - Returns: The resolved selection state.
  public mutating func resolve(
    state: State,
    devices: [SerialDevice],
    probes: [STLinkProbe],
    dfuDevices: [DFUDevice] = [],
    scope: Scope = .all,
    monitorConnected: Bool = false
  ) -> State {
    var next = state
    let devicePaths = Set(devices.map(\.id))
    let usbDevices = devices.filter(\.isUSB)
    let usbRegistryIDs = Set(usbDevices.map(\.registryID))
    let probeIDs = Set(probes.map(\.id))
    let dfuIDs = Set(dfuDevices.map(\.id))

    if scope.contains(.monitor) {
      let baseline = monitorBaseline
      let addedUSB =
        baseline.map { old in
          usbDevices.filter { !old.usbRegistryIDs.contains($0.registryID) }
        } ?? []

      if monitorConnected {
        // Never alter the listening port while a serial session is open. Only record bystander
        // devices while the active port is still present so a pending disconnect event is not lost.
        if let port = next.monitorPort, devicePaths.contains(port) {
          monitorBaseline = SerialBaseline(devicePaths: devicePaths, usbRegistryIDs: usbRegistryIDs)
        }
      } else {
        next.monitorPort = resolveSerialPort(
          current: next.monitorPort,
          devicePaths: devicePaths,
          usbDevices: usbDevices,
          addedUSB: addedUSB,
          previousDevicePaths: baseline?.devicePaths,
          suppressed: &suppressMonitorAutoSelect
        )
        monitorBaseline = SerialBaseline(devicePaths: devicePaths, usbRegistryIDs: usbRegistryIDs)
      }
    }

    if scope.contains(.flash) {
      let baseline = flashBaseline
      let addedUSB =
        baseline.map { old in
          usbDevices.filter { !old.usbRegistryIDs.contains($0.registryID) }
        } ?? []
      let removedDevicePaths =
        baseline.map { old in
          old.devicePaths.subtracting(devicePaths)
        } ?? []
      let addedProbes =
        baseline.map { old in
          probes.filter { !old.probeIDs.contains($0.id) }
        } ?? []
      let removedProbes =
        baseline.map { old in
          old.probeIDs.subtracting(probeIDs)
        } ?? []
      let addedDFU =
        baseline.map { old in
          dfuDevices.filter { !old.dfuIDs.contains($0.id) }
        } ?? []
      let removedDFU =
        baseline.map { old in
          old.dfuIDs.subtracting(dfuIDs)
        } ?? []

      next.flashPort = resolveSerialPort(
        current: next.flashPort,
        devicePaths: devicePaths,
        usbDevices: usbDevices,
        addedUSB: addedUSB,
        previousDevicePaths: baseline?.devicePaths,
        suppressed: &suppressFlashPortAutoSelect
      )

      next.selectedProbeID = resolveTargetID(
        current: next.selectedProbeID,
        devices: probes,
        presentIDs: probeIDs,
        added: addedProbes,
        canIdentify: { $0.canIdentify(among: $1) }
      )

      next.selectedDFUID = resolveTargetID(
        current: next.selectedDFUID,
        devices: dfuDevices,
        presentIDs: dfuIDs,
        added: addedDFU,
        canIdentify: { $0.canIdentify(among: $1) }
      )

      let hasSWD = !probes.isEmpty
      let hasDFU = !dfuDevices.isEmpty
      let hasSelectedFlashSerial = next.flashPort.map { devicePaths.contains($0) } ?? false
      let hasUART = hasSelectedFlashSerial || !usbDevices.isEmpty

      next.flashMethod = resolveFlashMethod(
        current: next.flashMethod,
        hasSWD: hasSWD,
        hasDFU: hasDFU,
        hasUART: hasUART,
        addedProbes: addedProbes,
        removedProbes: removedProbes,
        addedDFU: addedDFU,
        removedDFU: removedDFU,
        addedUSB: addedUSB,
        removedDevicePaths: removedDevicePaths
      )

      flashBaseline = FlashBaseline(
        devicePaths: devicePaths, usbRegistryIDs: usbRegistryIDs, probeIDs: probeIDs,
        dfuIDs: dfuIDs)
    }

    return next
  }

  private func resolveSerialPort(
    current: String?,
    devicePaths: Set<String>,
    usbDevices: [SerialDevice],
    addedUSB: [SerialDevice],
    previousDevicePaths: Set<String>?,
    suppressed: inout Bool
  ) -> String? {
    if !addedUSB.isEmpty {
      suppressed = false
    }

    if let current, devicePaths.contains(current) {
      return current
    }

    if let current,
      let previousDevicePaths,
      previousDevicePaths.contains(current),
      addedUSB.isEmpty,
      !usbDevices.isEmpty
    {
      suppressed = true
      return current
    }

    guard !suppressed else { return current }

    if addedUSB.count == 1 {
      return addedUSB[0].id
    }

    if usbDevices.count == 1 {
      return usbDevices[0].id
    }

    return current
  }

  private func resolveTargetID<Device: Identifiable>(
    current: UInt64?,
    devices: [Device],
    presentIDs: Set<UInt64>,
    added: [Device],
    canIdentify: (Device, [Device]) -> Bool
  ) -> UInt64? where Device.ID == UInt64 {
    if let current, presentIDs.contains(current) {
      return current
    }
    if devices.count == 1 {
      return devices[0].id
    }
    if added.count == 1, canIdentify(added[0], devices) {
      return added[0].id
    }
    return nil
  }

  private mutating func resolveFlashMethod(
    current: FlashMethod,
    hasSWD: Bool,
    hasDFU: Bool,
    hasUART: Bool,
    addedProbes: [STLinkProbe],
    removedProbes: Set<UInt64>,
    addedDFU: [DFUDevice],
    removedDFU: Set<UInt64>,
    addedUSB: [SerialDevice],
    removedDevicePaths: Set<String>
  ) -> FlashMethod {
    if let preference = flashMethodPreference {
      let preferred: FlashMethod
      let isManual: Bool
      switch preference {
      case .manual(let method):
        preferred = method
        isManual = true
      case .saved(let method):
        preferred = method
        isManual = false
      }

      if preferred != .swd, !addedProbes.isEmpty {
        flashMethodPreference = nil
        return .swd
      }
      if preferred == .uart, !addedDFU.isEmpty {
        flashMethodPreference = nil
        return .dfu
      }

      let hasPreferred = isMethodAvailable(
        preferred, hasSWD: hasSWD, hasDFU: hasDFU, hasUART: hasUART)
      if !hasPreferred {
        let manualRemovalTriggered: Bool =
          switch preferred {
          case .uart: !removedDevicePaths.isEmpty
          case .swd: !removedProbes.isEmpty || !addedDFU.isEmpty || !addedUSB.isEmpty
          case .dfu: !removedDFU.isEmpty || !addedUSB.isEmpty
          }
        let shouldFallback = !isManual || manualRemovalTriggered
        if shouldFallback,
          let fallback = bestAvailableMethod(hasSWD: hasSWD, hasDFU: hasDFU, hasUART: hasUART)
        {
          flashMethodPreference = nil
          return fallback
        }
      }
      return preferred
    }

    return bestAvailableMethod(hasSWD: hasSWD, hasDFU: hasDFU, hasUART: hasUART) ?? current
  }

  private func isMethodAvailable(
    _ method: FlashMethod, hasSWD: Bool, hasDFU: Bool, hasUART: Bool
  ) -> Bool {
    switch method {
    case .swd: hasSWD
    case .dfu: hasDFU
    case .uart: hasUART
    }
  }

  private func bestAvailableMethod(hasSWD: Bool, hasDFU: Bool, hasUART: Bool) -> FlashMethod? {
    if hasSWD { return .swd }
    if hasDFU { return .dfu }
    if hasUART { return .uart }
    return nil
  }
}
