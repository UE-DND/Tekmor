import Darwin
import Foundation
import IOKit
import IOKit.serial
import Synchronization

/// A discovered macOS serial callout device (`/dev/cu.*`).
public struct SerialDevice: Identifiable, Hashable, Sendable {
  /// USB descriptor values that identify a serial port across re-enumeration.
  public struct USBIdentity: Hashable, Sendable {
    public let vendorID: UInt16
    public let productID: UInt16
    public let serialNumber: String
    public let interfaceNumber: UInt8?

    /// Creates an identity from the device and, when available, interface descriptors.
    public init(vendorID: UInt16, productID: UInt16, serialNumber: String, interfaceNumber: UInt8?)
    {
      self.vendorID = vendorID
      self.productID = productID
      self.serialNumber = serialNumber
      self.interfaceNumber = interfaceNumber
    }
  }

  public let id: String
  public let label: String
  public let registryID: UInt64
  /// Whether this serial port is backed by a USB device in the I/O Registry.
  public let isUSB: Bool
  /// The USB product name reported by the backing USB device, when available.
  public let productName: String?
  /// The identity reported by a USB device that supplies a serial number.
  public let usbIdentity: USBIdentity?

  /// Creates a serial device descriptor.
  public init(
    id: String, label: String, registryID: UInt64, isUSB: Bool = false,
    productName: String? = nil, usbIdentity: USBIdentity? = nil
  ) {
    self.id = id
    self.label = label
    self.registryID = registryID
    self.isUSB = isUSB
    self.productName = productName
    self.usbIdentity = usbIdentity
  }

  /// A user-facing name combining the USB product name (when present) and BSD callout name.
  public var displayName: String {
    if let productName, !productName.isEmpty {
      return "\(productName) · \(label)"
    }
    return label
  }

  /// Returns whether both descriptors refer to the same physical or callout serial port.
  public func isSamePort(as other: SerialDevice) -> Bool {
    registryID == other.registryID || id == other.id
  }
}

/// A connected ST-LINK debug probe discovered through USB.
public struct STLinkProbe: Identifiable, Hashable, Sendable {
  public let id: UInt64
  public let label: String
  public let serialNumber: String?

  /// Creates an ST-LINK probe descriptor.
  public init(id: UInt64, label: String, serialNumber: String?) {
    self.id = id
    self.label = label
    self.serialNumber = serialNumber
  }

  /// Returns whether CubeProgrammer can address this probe unambiguously among connected probes.
  public func canIdentify(among probes: [STLinkProbe]) -> Bool {
    DeviceDiscovery.canIdentifyUSBDevice(serialNumber: serialNumber, in: probes.map(\.serialNumber))
  }
}

/// A connected STM32 USB DFU bootloader device (`0x0483:0xDF11`) discovered through USB.
public struct DFUDevice: Identifiable, Hashable, Sendable {
  public let id: UInt64
  public let label: String
  public let serialNumber: String?

  /// Creates an STM32 USB DFU device descriptor.
  public init(id: UInt64, label: String, serialNumber: String?) {
    self.id = id
    self.label = label
    self.serialNumber = serialNumber
  }

  /// Returns whether CubeProgrammer can address this DFU device unambiguously among connected
  /// DFU devices.
  public func canIdentify(among devices: [DFUDevice]) -> Bool {
    DeviceDiscovery.canIdentifyUSBDevice(
      serialNumber: serialNumber, in: devices.map(\.serialNumber))
  }
}

public enum DeviceDiscovery {
  fileprivate static func canIdentifyUSBDevice(
    serialNumber: String?, in serialNumbers: [String?]
  ) -> Bool {
    serialNumbers.count == 1
      || (serialNumber.map { serial in
        serialNumbers.filter { $0 == serial }.count == 1
      } ?? false)
  }

  public static func serial() -> [SerialDevice] {
    scan(kIOSerialBSDServiceValue) { service in
      guard let path = property(service, kIOCalloutDeviceKey) as? String,
        path.hasPrefix("/dev/cu."),
        !path.hasSuffix("Bluetooth-Incoming-Port"), !path.hasSuffix("debug-console"),
        let id = registryID(service)
      else { return nil }
      let name = URL(filePath: path).lastPathComponent
      let usb = usbDeviceInfo(service)
      return SerialDevice(
        id: path, label: name, registryID: id, isUSB: usb.isUSB, productName: usb.productName,
        usbIdentity: usb.identity)
    }.sorted { $0.id < $1.id }
  }

  public static func probes() -> [STLinkProbe] {
    let products = Set([0x3744, 0x3748, 0x374b, 0x374d, 0x374e, 0x374f, 0x3752, 0x3753, 0x3754])
    return scan("IOUSBHostDevice") { service in
      guard (property(service, "idVendor") as? NSNumber)?.intValue == 0x0483,
        let product = (property(service, "idProduct") as? NSNumber)?.intValue,
        products.contains(product),
        let id = registryID(service)
      else { return nil }
      let name =
        trimmedUSBString(service, keys: ["USB Product Name", "kUSBProductString"]) ?? "ST-LINK"
      let usableSerial = usableUSBSerial(
        service, keys: ["USB Serial Number", "kUSBSerialNumberString"])
      return STLinkProbe(id: id, label: name, serialNumber: usableSerial)
    }
  }

  /// Discovers connected STM32 USB DFU bootloader devices (`VID 0x0483`, `PID 0xDF11`).
  public static func dfuDevices() -> [DFUDevice] {
    scan("IOUSBHostDevice") { service -> DFUDevice? in
      guard (property(service, "idVendor") as? NSNumber)?.intValue == 0x0483,
        (property(service, "idProduct") as? NSNumber)?.intValue == 0xDF11,
        let id = registryID(service)
      else { return nil }
      let name =
        trimmedUSBString(service, keys: ["USB Product Name", "kUSBProductString"]) ?? "STM32 DFU"
      let usableSerial = usableUSBSerial(
        service, keys: ["USB Serial Number", "kUSBSerialNumberString"])
      return DFUDevice(id: id, label: name, serialNumber: usableSerial)
    }.sorted { $0.id < $1.id }
  }

  private static func trimmedUSBString(_ service: io_service_t, keys: [String]) -> String? {
    for key in keys {
      if let raw = property(service, key) as? String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if !trimmed.isEmpty { return trimmed }
      }
    }
    return nil
  }

  private static func usableUSBSerial(_ service: io_service_t, keys: [String]) -> String? {
    guard let serial = trimmedUSBString(service, keys: keys),
      serial.wholeMatch(of: /^[a-zA-Z0-9_-]+$/) != nil
    else { return nil }
    return serial
  }

  private static func scan<T>(_ service: String, map: (io_service_t) -> T?) -> [T] {
    var iterator: io_iterator_t = 0
    guard let query = IOServiceMatching(service),
      IOServiceGetMatchingServices(kIOMainPortDefault, query, &iterator) == KERN_SUCCESS
    else { return [] }
    defer { IOObjectRelease(iterator) }
    var items: [T] = []
    while true {
      let entry = IOIteratorNext(iterator)
      if entry == 0 { return items }
      if let item = map(entry) { items.append(item) }
      IOObjectRelease(entry)
    }
  }

  private static func property(_ service: io_service_t, _ key: String) -> Any? {
    IORegistryEntryCreateCFProperty(service, key as CFString, kCFAllocatorDefault, 0)?
      .takeRetainedValue()
  }

  private static func registryID(_ service: io_service_t) -> UInt64? {
    var id: UInt64 = 0
    return IORegistryEntryGetRegistryEntryID(service, &id) == KERN_SUCCESS ? id : nil
  }

  private static func usbDeviceInfo(_ service: io_service_t) -> (
    isUSB: Bool, productName: String?, identity: SerialDevice.USBIdentity?
  ) {
    var iterator: io_iterator_t = 0
    guard
      IORegistryEntryCreateIterator(
        service, kIOServicePlane,
        IOOptionBits(kIORegistryIterateRecursively | kIORegistryIterateParents),
        &iterator
      ) == KERN_SUCCESS
    else { return (false, nil, nil) }
    defer { IOObjectRelease(iterator) }
    var interfaceNumber: UInt8?
    while true {
      let parent = IOIteratorNext(iterator)
      if parent == 0 { return (false, nil, nil) }
      defer { IOObjectRelease(parent) }
      if interfaceNumber == nil,
        IOObjectConformsTo(parent, "IOUSBHostInterface") != 0
          || IOObjectConformsTo(parent, "IOUSBInterface") != 0
      {
        interfaceNumber = (property(parent, "bInterfaceNumber") as? NSNumber)?.uint8Value
      }
      if IOObjectConformsTo(parent, "IOUSBHostDevice") != 0
        || IOObjectConformsTo(parent, "IOUSBDevice") != 0
      {
        let productName = trimmedUSBString(
          parent, keys: ["USB Product Name", "kUSBProductString"])
        var identity: SerialDevice.USBIdentity?
        if let vendorID = property(parent, "idVendor") as? NSNumber,
          let productID = property(parent, "idProduct") as? NSNumber,
          let serialNumber = trimmedUSBString(
            parent, keys: ["USB Serial Number", "kUSBSerialNumberString"])
        {
          identity = SerialDevice.USBIdentity(
            vendorID: vendorID.uint16Value, productID: productID.uint16Value,
            serialNumber: serialNumber, interfaceNumber: interfaceNumber)
        }
        return (true, productName, identity)
      }
    }
  }
}

/// Observes IOKit USB and serial arrival/removal events and emits debounced notifications.
public final class DeviceMonitor: Sendable {
  private final class CallbackBox: Sendable {
    private struct State: Sendable {
      var active = true
      var generation: UInt64 = 0
    }

    private let queue: DispatchQueue
    private let state = Mutex(State())
    private let onChange: @Sendable () -> Void

    init(queue: DispatchQueue, onChange: @escaping @Sendable () -> Void) {
      self.queue = queue
      self.onChange = onChange
    }

    func scheduleNotification() {
      let ticket = state.withLock { state -> UInt64? in
        guard state.active else { return nil }
        state.generation &+= 1
        return state.generation
      }
      guard let ticket else { return }
      queue.asyncAfter(deadline: .now() + .milliseconds(150)) { [weak self] in
        guard let self else { return }
        let shouldNotify = self.state.withLock { $0.active && $0.generation == ticket }
        if shouldNotify { self.onChange() }
      }
    }

    func cancel() {
      state.withLock { $0.active = false }
    }
  }

  private struct Resources: @unchecked Sendable {
    var port: IONotificationPortRef?
    var iterators: [io_iterator_t] = []
    var context: Unmanaged<CallbackBox>?
  }

  private let queue = DispatchQueue(label: "app.tekmor.deviceMonitor")
  private let resources = Mutex(Resources())

  /// Starts observing IOKit serial and USB attach/detach notifications.
  public init(onChange: @escaping @Sendable () -> Void) {
    guard let port = IONotificationPortCreate(kIOMainPortDefault) else { return }
    IONotificationPortSetDispatchQueue(port, queue)
    let box = CallbackBox(queue: queue, onChange: onChange)
    let context = Unmanaged.passRetained(box)
    let pointer = context.toOpaque()
    var iterators: [io_iterator_t] = []

    let callback: IOServiceMatchingCallback = { refcon, iterator in
      DeviceMonitor.drain(iterator)
      guard let refcon else { return }
      let box = Unmanaged<CallbackBox>.fromOpaque(refcon).takeUnretainedValue()
      box.scheduleNotification()
    }

    for service in [kIOSerialBSDServiceValue, "IOUSBHostDevice"] {
      for event in [kIOFirstMatchNotification, kIOTerminatedNotification] {
        guard let matching = IOServiceMatching(service) else { continue }
        var iterator: io_iterator_t = 0
        let status = IOServiceAddMatchingNotification(
          port, event, matching, callback, pointer, &iterator)
        if status == KERN_SUCCESS {
          Self.drain(iterator)
          iterators.append(iterator)
        }
      }
    }

    resources.withLock { state in
      state.port = port
      state.iterators = iterators
      state.context = context
    }
  }

  /// Stops receiving IOKit notifications and releases underlying system resources.
  public func stop() {
    let released = resources.withLock { state -> Resources in
      let current = state
      state = Resources()
      return current
    }
    for iterator in released.iterators {
      IOObjectRelease(iterator)
    }
    if let port = released.port {
      IONotificationPortDestroy(port)
    }
    if let context = released.context {
      context.takeUnretainedValue().cancel()
      queue.async {
        _ = context.takeRetainedValue()
      }
    }
  }

  deinit { stop() }

  private static func drain(_ iterator: io_iterator_t) {
    while true {
      let service = IOIteratorNext(iterator)
      if service == 0 { return }
      IOObjectRelease(service)
    }
  }
}

public final class SerialConnection: Sendable {
  private let fd: Int32
  private let queue = DispatchQueue(label: "app.tekmor.serial")
  private let source: DispatchSourceRead
  private let sending = Mutex(false)
  private let shutdown = SerialShutdown()
  public let device: SerialDevice

  public convenience init(
    device: SerialDevice, settings: SerialSettings,
    receive: @escaping @Sendable (Data) -> Void, disconnected: @escaping ToolLog
  ) throws {
    try settings.validate()
    guard DeviceDiscovery.serial().contains(device) else {
      throw Self.serialError(ENODEV, device: device)
    }
    let fd = open(device.id, O_RDWR | O_NOCTTY | O_NONBLOCK | O_CLOEXEC)
    guard fd >= 0 else { throw Self.serialError(errno, device: device) }
    do {
      try Self.setup(fd, settings: settings, device: device)
    } catch {
      Darwin.close(fd)
      throw error
    }
    self.init(device: device, descriptor: fd, receive: receive, disconnected: disconnected)
  }

  // Takes ownership of an open, nonblocking descriptor.
  init(
    device: SerialDevice, descriptor fd: Int32,
    receive: @escaping @Sendable (Data) -> Void, disconnected: @escaping ToolLog
  ) {
    self.device = device
    self.fd = fd
    let readSource = DispatchSource.makeReadSource(fileDescriptor: fd, queue: queue)
    source = readSource
    readSource.setEventHandler { [weak self] in
      guard let self else { return }
      var buffer = [UInt8](repeating: 0, count: 4096)
      for _ in 0..<16 {
        guard !self.source.isCancelled else { return }
        let count = Darwin.read(fd, &buffer, buffer.count)
        if count > 0 {
          receive(Data(buffer.prefix(count)))
        } else if count < 0 && errno == EINTR {
          continue
        } else if count < 0 && (errno == EAGAIN || errno == EWOULDBLOCK) {
          return
        } else {
          disconnected(
            TekmorLocalization.core(
              .init(
                "core.hardware.serialPortDisconnected",
                defaultValue: "Serial port \(device.label) disconnected.",
                bundle: .atURL(Bundle.module.bundleURL))))
          self.source.cancel()
          return
        }
      }
    }
    readSource.setCancelHandler { [shutdown] in
      Darwin.close(fd)
      shutdown.finish()
    }
    readSource.activate()
  }

  /// Queues bytes to the serial driver. A failure can occur after a partial write.
  public func send(_ bytes: Data) async throws {
    guard !bytes.isEmpty else { return }
    guard
      sending.withLock({ active in
        guard !active else { return false }
        active = true
        return true
      })
    else {
      throw Self.sendError(device)
    }
    defer { sending.withLock { $0 = false } }

    let clock = ContinuousClock()
    var deadline = clock.now + .seconds(5)
    var written = 0
    while written < bytes.count {
      try Task.checkCancellation()
      let offset = written
      let count = try await withCheckedThrowingContinuation {
        (continuation: CheckedContinuation<Int, any Error>) in
        queue.async { [self] in
          guard !source.isCancelled else {
            continuation.resume(throwing: Self.sendError(device))
            return
          }
          let result = bytes.withUnsafeBytes { buffer in
            guard let address = buffer.baseAddress else { return 0 }
            return Darwin.write(fd, address.advanced(by: offset), buffer.count - offset)
          }
          let code = errno
          if result >= 0 {
            continuation.resume(returning: result)
          } else if code == EINTR || code == EAGAIN || code == EWOULDBLOCK {
            continuation.resume(returning: 0)
          } else {
            continuation.resume(throwing: Self.sendError(device, code: code))
          }
        }
      }
      if count > 0 {
        written += count
        deadline = clock.now + .seconds(5)
      } else {
        guard clock.now < deadline else { throw Self.sendError(device) }
        try await Task.sleep(for: .milliseconds(10))
      }
    }
  }

  public func close() async {
    source.cancel()
    await shutdown.wait()
  }

  deinit { source.cancel() }

  private static func setup(_ fd: Int32, settings: SerialSettings, device: SerialDevice) throws {
    var options = termios()
    // TIOCEXCL has no data argument. It prevents another monitor from opening the port.
    guard ioctl(fd, 0x2000_740d) == 0, tcgetattr(fd, &options) == 0 else {
      throw serialError(errno, device: device)
    }
    cfmakeraw(&options)
    options.c_cflag &= ~tcflag_t(CSIZE | PARENB | PARODD | CSTOPB | HUPCL | CCTS_OFLOW | CRTS_IFLOW)
    options.c_cflag |= tcflag_t(CS8 | CLOCAL | CREAD)
    if settings.parity != .none {
      options.c_cflag |= tcflag_t(PARENB)
      if settings.parity == .odd { options.c_cflag |= tcflag_t(PARODD) }
    }
    if settings.stopBits == 2 { options.c_cflag |= tcflag_t(CSTOPB) }
    let needsCustomSpeed = settings.baud > 230400
    let standardSpeed = speed_t(needsCustomSpeed ? 115200 : settings.baud)
    guard cfsetspeed(&options, standardSpeed) == 0,
      tcsetattr(fd, TCSANOW, &options) == 0
    else { throw serialError(errno, device: device) }
    if needsCustomSpeed {
      var speed = speed_t(settings.baud)
      // IOSSIOSPEED is _IOW('T', 2, speed_t) in IOKit/serial/ioss.h.
      let setSpeed = UInt(0x8000_5402) | (UInt(MemoryLayout<speed_t>.size) << 16)
      guard ioctl(fd, setSpeed, &speed) == 0 else { throw serialError(errno, device: device) }
    }
  }

  private static func sendError(_ device: SerialDevice, code: Int32? = nil) -> any Error {
    let message = TekmorLocalization.core(
      .init(
        "core.hardware.serialSendFailed",
        defaultValue:
          "Could not finish sending to \(device.label). Some bytes may have been sent.",
        bundle: .atURL(Bundle.module.bundleURL)))
    if let code {
      return NSError(
        domain: NSPOSIXErrorDomain, code: Int(code), userInfo: [NSLocalizedDescriptionKey: message])
    }
    return TekmorError(message)
  }

  private static func serialError(_ code: Int32, device: SerialDevice) -> NSError {
    let message =
      switch code {
      case EBUSY, EACCES:
        TekmorLocalization.core(
          .init(
            "core.hardware.serialOpenFailed",
            defaultValue:
              "Cannot open serial port \(device.label). Close any program using it and check access permissions.",
            bundle: .atURL(Bundle.module.bundleURL)))
      case ENODEV, ENOENT, ENXIO:
        TekmorLocalization.core(
          .init(
            "core.hardware.serialDisconnected",
            defaultValue: "Serial port disconnected. Reconnect it and select the port again.",
            bundle: .atURL(Bundle.module.bundleURL)))
      default:
        TekmorLocalization.core(
          .init(
            "core.hardware.serialConfigFailed",
            defaultValue:
              "Cannot configure serial port \(device.label) (\(String(cString: strerror(code)))). Check the USB connection.",
            bundle: .atURL(Bundle.module.bundleURL)))
      }
    return NSError(
      domain: NSPOSIXErrorDomain, code: Int(code), userInfo: [NSLocalizedDescriptionKey: message])
  }
}

private final class SerialShutdown: Sendable {
  private enum State {
    case open([CheckedContinuation<Void, Never>])
    case closed
  }

  private let state = Mutex(State.open([]))

  func finish() {
    let waiting = state.withLock { state -> [CheckedContinuation<Void, Never>] in
      guard case .open(let waiting) = state else { return [] }
      state = .closed
      return waiting
    }
    for continuation in waiting {
      continuation.resume()
    }
  }

  func wait() async {
    await withCheckedContinuation { continuation in
      let resume = state.withLock { state in
        guard case .open(var waiting) = state else { return true }
        waiting.append(continuation)
        state = .open(waiting)
        return false
      }
      if resume { continuation.resume() }
    }
  }
}

/// Decodes a byte stream while retaining incomplete UTF-8 sequences between reads.
public struct SerialDecoder {
  public init() {}

  public mutating func append(_ input: Data) -> String {
    append(Array(input)[...])
  }

  /// Finishes the stream, replacing any incomplete UTF-8 sequence.
  public mutating func finish() -> String {
    defer { bytes.removeAll(keepingCapacity: true) }
    return String(decoding: bytes, as: UTF8.self)
  }

  private var bytes: [UInt8] = []

  mutating func append(_ input: ArraySlice<UInt8>) -> String {
    bytes.append(contentsOf: input)
    let end = bytes.endIndex
    var index = end
    while index > max(0, end - 3), bytes[index - 1] & 0xc0 == 0x80 { index -= 1 }
    if index > 0 {
      let lead = bytes[index - 1]
      let width =
        if lead < 0x80 {
          1
        } else if lead & 0xe0 == 0xc0 {
          2
        } else if lead & 0xf0 == 0xe0 {
          3
        } else if lead & 0xf8 == 0xf0 {
          4
        } else {
          1
        }
      if end - (index - 1) < width {
        let text = String(decoding: bytes.prefix(index - 1), as: UTF8.self)
        bytes = Array(bytes.suffix(from: index - 1))
        return text
      }
    }
    let text = String(decoding: bytes, as: UTF8.self)
    bytes.removeAll(keepingCapacity: true)
    return text
  }
}

public enum ChipReadStatus: Equatable, Sendable {
  case reading
  case needsTool(String)
  case failed(String)
  case ready(ChipInformation)

  public var chip: ChipInformation? {
    if case .ready(let chip) = self { return chip }
    return nil
  }

  public var needsTool: Bool {
    if case .needsTool = self { return true }
    return false
  }
}

public struct ChipReadings: Sendable {
  private var entries: [UInt64: ChipReadStatus] = [:]

  public init() {}

  public subscript(id: UInt64) -> ChipReadStatus? {
    get { entries[id] }
    set { entries[id] = newValue }
  }

  public mutating func retainConnections(_ connected: Set<UInt64>) {
    if entries.keys.contains(where: { !connected.contains($0) }) {
      entries = entries.filter { connected.contains($0.key) }
    }
  }

  public func shouldRead(_ id: UInt64, toolsReady: Bool) -> Bool {
    entries[id] == nil || (entries[id]?.needsTool == true && toolsReady)
  }
}
