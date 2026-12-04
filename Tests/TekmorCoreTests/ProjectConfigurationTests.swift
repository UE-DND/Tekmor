import Foundation
import Testing

@testable import TekmorCore

@Test func projectConfigurationValidatesRuntimeSettings() throws {
  var configuration = ProjectConfiguration()
  try configuration.validate()

  configuration.cmake = CMakeSettings(configurePreset: "Debug", target: "Blink_Test")
  configuration.flash = .swd
  try configuration.validate()

  var toolchainOnly = ProjectConfiguration()
  toolchainOnly.cmake = CMakeSettings(target: "Blink", toolchainFile: "cmake/gcc-arm.cmake")
  try toolchainOnly.validate()

  var outsideToolchain = ProjectConfiguration()
  outsideToolchain.cmake = CMakeSettings(target: "Build", toolchainFile: "../outside.cmake")
  #expect(throws: TekmorError.self) { try outsideToolchain.validate() }

  var absoluteToolchain = ProjectConfiguration()
  absoluteToolchain.cmake = CMakeSettings(toolchainFile: "/tmp/toolchain.cmake")
  #expect(throws: TekmorError.self) { try absoluteToolchain.validate() }

  var conflictingPresetAndToolchain = ProjectConfiguration()
  conflictingPresetAndToolchain.cmake = CMakeSettings(
    configurePreset: "Debug", toolchainFile: "cmake/gcc-arm.cmake")
  #expect(throws: TekmorError.self) { try conflictingPresetAndToolchain.validate() }

  var invalidTarget = ProjectConfiguration()
  invalidTarget.cmake.target = "-bad"
  #expect(throws: TekmorError.self) { try invalidTarget.validate() }

  var invalidSerial = ProjectConfiguration()
  invalidSerial.serial.baud = 12345
  #expect(throws: TekmorError.self) { try invalidSerial.validate() }
}
