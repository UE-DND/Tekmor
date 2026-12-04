import Foundation
import TekmorCore
import Testing

@testable import Tekmor

@MainActor
struct WorkspaceConfigurationTests {
  @Test func updatesBuildTypeAndFlashOptions() throws {
    try #require(Workspace.isHostingAppTests)
    let suiteName = "app.tekmor.tests.\(UUID().uuidString)"
    let defaults = try #require(UserDefaults(suiteName: suiteName))
    defer { defaults.removePersistentDomain(forName: suiteName) }

    let workspace = Workspace(
      preferences: defaults, discoverSerial: { [] }, discoverProbes: { [] }, discoverDFU: { [] })

    workspace.setBuildType(.minSizeRel)
    #expect(workspace.configuration.cmake.buildType == .minSizeRel)

    workspace.setSWDMode(.underReset)
    workspace.setSWDFrequencyKHz(950)
    workspace.setUARTFlashBaudRate(460800)
    #expect(workspace.configuration.flashOptions.swdMode == .underReset)
    #expect(workspace.configuration.flashOptions.swdFrequencyKHz == 950)
    #expect(workspace.configuration.flashOptions.uartBaudRate == 460800)
  }
}
