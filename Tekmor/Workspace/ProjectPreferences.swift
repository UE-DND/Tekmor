import Foundation
import TekmorCore

/// App-local selections for a project root. CMake inputs stay in memory when in use.
struct ProjectPreferences: Codable {
  private static let key = "projectPreferences.v1"

  let configuration: ProjectConfiguration
  let monitorPort: String?
  let flashPort: String?
  let dfuSerialNumber: String?
  let receiveFormat: SerialFormat
  let sendFormat: SerialFormat
  let lineEnding: SerialLineEnding
  let snippets: [SerialSnippet]

  init(
    configuration: ProjectConfiguration,
    monitorPort: String?,
    flashPort: String?,
    dfuSerialNumber: String? = nil,
    receiveFormat: SerialFormat = .text,
    sendFormat: SerialFormat = .text,
    lineEnding: SerialLineEnding = .none,
    snippets: [SerialSnippet] = []
  ) {
    self.configuration = configuration
    self.monitorPort = monitorPort
    self.flashPort = flashPort
    self.dfuSerialNumber = dfuSerialNumber
    self.receiveFormat = receiveFormat
    self.sendFormat = sendFormat
    self.lineEnding = lineEnding
    self.snippets = snippets
  }

  private enum CodingKeys: String, CodingKey {
    case preset, target, toolchain, buildType, method, flashOptions, baud, parity, stopBits
    case monitorPort, flashPort, dfuSerialNumber, receiveFormat, sendFormat, lineEnding, snippets
  }

  init(from decoder: any Decoder) throws {
    let values = try decoder.container(keyedBy: CodingKeys.self)
    var configuration = ProjectConfiguration()
    configuration.cmake = CMakeSettings(
      configurePreset: try values.decodeIfPresent(String.self, forKey: .preset),
      target: try values.decodeIfPresent(String.self, forKey: .target),
      toolchainFile: try values.decodeIfPresent(String.self, forKey: .toolchain),
      buildType: try values.decodeIfPresent(CMakeBuildType.self, forKey: .buildType) ?? .debug)
    if let rawMethod = try values.decodeIfPresent(String.self, forKey: .method) {
      guard let method = FlashMethod(rawValue: rawMethod) else {
        throw DecodingError.dataCorruptedError(
          forKey: .method, in: values, debugDescription: "Unknown flash method: \(rawMethod)")
      }
      configuration.flash = method
    }
    configuration.flashOptions =
      try values.decodeIfPresent(FlashOptions.self, forKey: .flashOptions) ?? FlashOptions()
    let defaults = SerialSettings()
    configuration.serial.baud = try values.decodeIfPresent(Int.self, forKey: .baud) ?? defaults.baud
    if let rawParity = try values.decodeIfPresent(String.self, forKey: .parity) {
      guard let parity = SerialSettings.Parity(rawValue: rawParity) else {
        throw DecodingError.dataCorruptedError(
          forKey: .parity, in: values, debugDescription: "Unknown serial parity: \(rawParity)")
      }
      configuration.serial.parity = parity
    }
    configuration.serial.stopBits =
      try values.decodeIfPresent(Int.self, forKey: .stopBits) ?? defaults.stopBits
    try configuration.validate()
    self.configuration = configuration
    monitorPort = try values.decodeIfPresent(String.self, forKey: .monitorPort)
    flashPort = try values.decodeIfPresent(String.self, forKey: .flashPort)
    dfuSerialNumber = try values.decodeIfPresent(String.self, forKey: .dfuSerialNumber)
    receiveFormat = try values.decodeIfPresent(SerialFormat.self, forKey: .receiveFormat) ?? .text
    sendFormat = try values.decodeIfPresent(SerialFormat.self, forKey: .sendFormat) ?? .text
    lineEnding = try values.decodeIfPresent(SerialLineEnding.self, forKey: .lineEnding) ?? .none
    snippets = try values.decodeIfPresent([SerialSnippet].self, forKey: .snippets) ?? []
  }

  func encode(to encoder: any Encoder) throws {
    var values = encoder.container(keyedBy: CodingKeys.self)
    try values.encodeIfPresent(configuration.cmake.configurePreset, forKey: .preset)
    try values.encodeIfPresent(configuration.cmake.target, forKey: .target)
    try values.encodeIfPresent(configuration.cmake.toolchainFile, forKey: .toolchain)
    try values.encode(configuration.cmake.buildType, forKey: .buildType)
    try values.encode(configuration.flash.rawValue, forKey: .method)
    try values.encode(configuration.flashOptions, forKey: .flashOptions)
    try values.encode(configuration.serial.baud, forKey: .baud)
    try values.encode(configuration.serial.parity.rawValue, forKey: .parity)
    try values.encode(configuration.serial.stopBits, forKey: .stopBits)
    try values.encodeIfPresent(monitorPort, forKey: .monitorPort)
    try values.encodeIfPresent(flashPort, forKey: .flashPort)
    try values.encodeIfPresent(dfuSerialNumber, forKey: .dfuSerialNumber)
    try values.encode(receiveFormat, forKey: .receiveFormat)
    try values.encode(sendFormat, forKey: .sendFormat)
    try values.encode(lineEnding, forKey: .lineEnding)
    try values.encode(snippets, forKey: .snippets)
  }

  static func load(for path: String, from defaults: UserDefaults) throws -> Self? {
    guard let record = try storedProjects(in: defaults)[path] else { return nil }
    guard let data = record as? Data else { throw CocoaError(.propertyListReadCorrupt) }
    return try PropertyListDecoder().decode(Self.self, from: data)
  }

  /// Moves the saved project selections when the destination has no saved selections.
  static func relocate(from oldPath: String, to newPath: String, in defaults: UserDefaults) throws {
    guard oldPath != newPath else { return }
    var projects = try storedProjects(in: defaults)
    guard projects[newPath] == nil, let data = projects.removeValue(forKey: oldPath) else { return }
    projects[newPath] = data
    defaults.set(projects, forKey: key)
  }

  func save(for path: String, in defaults: UserDefaults) throws {
    try configuration.validate()
    let data = try PropertyListEncoder().encode(self)
    var projects = try Self.storedProjects(in: defaults)
    projects[path] = data
    defaults.set(projects, forKey: Self.key)
  }

  private static func storedProjects(in defaults: UserDefaults) throws -> [String: Any] {
    guard let stored = defaults.object(forKey: key) else { return [:] }
    guard let projects = stored as? [String: Any] else {
      throw CocoaError(.propertyListReadCorrupt)
    }
    return projects
  }
}
