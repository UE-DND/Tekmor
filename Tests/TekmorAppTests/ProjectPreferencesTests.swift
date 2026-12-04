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
    ProjectPreferences(configuration: configuration, monitorPort: nil, flashPort: nil)
      .save(for: projectPath, in: defaults)

    let loaded = try #require(ProjectPreferences.load(for: projectPath, from: defaults))
    #expect(loaded.configuration.flash == .dfu)
    #expect(loaded.configuration.cmake.buildType == .release)
    #expect(loaded.configuration.flashOptions.swdMode == .underReset)
    #expect(loaded.configuration.flashOptions.swdFrequencyKHz == 480)
    #expect(loaded.configuration.flashOptions.uartBaudRate == 230400)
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
