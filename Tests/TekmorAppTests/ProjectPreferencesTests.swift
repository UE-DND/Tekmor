import Foundation
import TekmorCore
import Testing

@testable import Tekmor

@MainActor
struct ProjectPreferencesTests {
  @Test func projectPreferencesPersistBuildTypeAndFlashOptions() throws {
    let suiteName = "app.tekmor.tests.\(UUID().uuidString)"
    let defaults = try #require(UserDefaults(suiteName: suiteName))
    defer { defaults.removePersistentDomain(forName: suiteName) }

    var configuration = ProjectConfiguration()
    configuration.flash = .dfu
    configuration.cmake.buildType = .release
    configuration.flashOptions = FlashOptions(
      swdMode: .underReset, swdFrequencyKHz: 480, uartBaudRate: 230400)

    let projectPath = "/tmp/TekmorPrefsTest"
    try ProjectPreferences(configuration: configuration, monitorPort: nil, flashPort: nil)
      .save(for: projectPath, in: defaults)

    let loaded = try #require(try ProjectPreferences.load(for: projectPath, from: defaults))
    #expect(loaded.configuration.flash == .dfu)
    #expect(loaded.configuration.cmake.buildType == .release)
    #expect(loaded.configuration.flashOptions.swdMode == .underReset)
    #expect(loaded.configuration.flashOptions.swdFrequencyKHz == 480)
    #expect(loaded.configuration.flashOptions.uartBaudRate == 230400)
  }

  @Test func openingProjectWithInvalidSelectionsPreservesSavedData() throws {
    let suiteName = "app.tekmor.tests.\(UUID().uuidString)"
    let defaults = try #require(UserDefaults(suiteName: suiteName))
    defer { defaults.removePersistentDomain(forName: suiteName) }
    let project = URL.temporaryDirectory.resolvingSymlinksInPath()
      .appendingPathComponent("TekmorInvalidPreferences-\(UUID())")
    try FileManager.default.createDirectory(at: project, withIntermediateDirectories: false)
    defer { try? FileManager.default.removeItem(at: project) }
    try Data("project(Firmware C)\n".utf8).write(
      to: project.appendingPathComponent("CMakeLists.txt"))
    let data = try PropertyListSerialization.data(
      fromPropertyList: ["method": "unrecognized"], format: .binary, options: 0)
    defaults.set([project.path: data], forKey: "projectPreferences.v1")
    let workspace = Workspace(
      preferences: defaults, discoverSerial: { [] }, discoverProbes: { [] }, discoverDFU: { [] })

    try #require(workspace.acceptDrop([project]))

    #expect(workspace.project == nil)
    #expect(workspace.projectFolders.isEmpty)
    #expect(defaults.dictionary(forKey: "projectPreferences.v1")?[project.path] as? Data == data)
  }

  @Test func projectPreferencesUseDefaultsForMissingHardwareSettings() throws {
    let data = try PropertyListSerialization.data(
      fromPropertyList: ["target": "Blink", "monitorPort": "/dev/cu.test"],
      format: .binary, options: 0)

    let preferences = try PropertyListDecoder().decode(ProjectPreferences.self, from: data)

    #expect(preferences.configuration.flash == .uart)
    #expect(preferences.configuration.serial == SerialSettings())
    #expect(preferences.configuration.cmake.target == "Blink")
    #expect(preferences.monitorPort == "/dev/cu.test")
  }
}
