import Foundation
import TekmorCore
import Testing

@testable import Tekmor

@MainActor
struct ProjectRelocationTests {
  @Test(arguments: [false, true])
  func relocatesPreferencesAndKeepsExistingDestinationSelections(
    hasDestinationPreferences: Bool
  ) throws {
    try #require(Workspace.isHostingAppTests)
    let suiteName = "app.tekmor.tests.\(UUID().uuidString)"
    let defaults = try #require(UserDefaults(suiteName: suiteName))
    defer { defaults.removePersistentDomain(forName: suiteName) }

    let root = URL.temporaryDirectory.resolvingSymlinksInPath()
      .appendingPathComponent("TekmorRelocation-\(UUID())")
    let original = root.appendingPathComponent("Original")
    let moved = root.appendingPathComponent("Moved")
    try FileManager.default.createDirectory(at: original, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: root) }
    try Data("project(Firmware C)\n".utf8).write(
      to: original.appendingPathComponent("CMakeLists.txt"))

    var source = ProjectConfiguration()
    source.cmake = CMakeSettings(
      target: "Firmware", toolchainFile: "arm-gcc.cmake", buildType: .release)
    source.flash = .swd
    source.flashOptions.swdMode = .underReset
    let snippet = SerialSnippet(name: "Version", command: SerialCommand(input: "version"))
    try ProjectPreferences(
      configuration: source, monitorPort: nil, flashPort: nil, receiveFormat: .hex,
      snippets: [snippet]
    ).save(for: original.path, in: defaults)

    var destination = ProjectConfiguration()
    destination.cmake = CMakeSettings(
      target: "OtherFirmware", toolchainFile: "other.cmake", buildType: .minSizeRel)
    if hasDestinationPreferences {
      try ProjectPreferences(configuration: destination, monitorPort: nil, flashPort: nil)
        .save(for: moved.path, in: defaults)
    }

    let workspace = Workspace(
      preferences: defaults, discoverSerial: { [] }, discoverProbes: { [] }, discoverDFU: { [] })
    try #require(workspace.acceptDrop([original]))
    workspace.setProjectTint(.blue, for: original.path)
    try FileManager.default.moveItem(at: original, to: moved)
    workspace.relocateProject(original.path, to: moved)

    let expected = hasDestinationPreferences ? destination : source
    let saved = try #require(try ProjectPreferences.load(for: moved.path, from: defaults))
    #expect(workspace.project?.path == moved.path)
    #expect(workspace.projectFolders.map(\.path) == [moved.path])
    #expect(workspace.projectFolders.first?.tint == .blue)
    #expect(workspace.configuration == expected)
    #expect(saved.configuration == expected)
    #expect(saved.receiveFormat == (hasDestinationPreferences ? .text : .hex))
    #expect(saved.snippets == (hasDestinationPreferences ? [] : [snippet]))
    let old = try ProjectPreferences.load(for: original.path, from: defaults)
    #expect(old?.configuration == (hasDestinationPreferences ? source : nil))
  }
}
