import Foundation
import TekmorCore
import Testing

@testable import Tekmor

@MainActor
struct ProjectSidebarWorkspaceTests {
  @Test func workspaceSortsProjectsByRecentlyOpenedAndDetectsMissingFolders() async throws {
    try #require(Workspace.isHostingAppTests)
    let suiteName = "app.tekmor.tests.\(UUID().uuidString)"
    let defaults = try #require(UserDefaults(suiteName: suiteName))
    defer { defaults.removePersistentDomain(forName: suiteName) }

    let root = URL.temporaryDirectory.appendingPathComponent("TekmorSidebar-\(UUID())")
    let dirA = root.appendingPathComponent("Alpha")
    let dirB = root.appendingPathComponent("Beta")
    try FileManager.default.createDirectory(at: dirA, withIntermediateDirectories: true)
    try FileManager.default.createDirectory(at: dirB, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: root) }
    try Data("project(A C)\n".utf8).write(to: dirA.appendingPathComponent("CMakeLists.txt"))
    try Data("project(B C)\n".utf8).write(to: dirB.appendingPathComponent("CMakeLists.txt"))

    let workspace = Workspace(
      preferences: defaults, discoverSerial: { [] }, discoverProbes: { [] }, discoverDFU: { [] })
    try #require(workspace.acceptDrop([dirA]))
    try #require(workspace.acceptDrop([dirB]))

    // Re-open Alpha so Alpha becomes the most recently opened project.
    workspace.selectSidebarItem(.project(dirA.resolvingSymlinksInPath().standardizedFileURL.path))
    workspace.projectSortOrder = .recent
    #expect(workspace.displayedProjectFolders.first?.name == "Alpha")

    // Finish the initial scan before removing Beta while the workspace is in use.
    await workspace.refreshProjectAvailability()
    let beta = dirB.resolvingSymlinksInPath().standardizedFileURL
    try FileManager.default.removeItem(at: beta)
    workspace.selectSidebarItem(.project(beta.path))
    #expect(workspace.project?.lastPathComponent == "Alpha")
    let missingBeta = try #require(workspace.projectFolders.first { $0.path == beta.path })
    #expect(!missingBeta.existsOnDisk)

    try FileManager.default.createDirectory(at: beta, withIntermediateDirectories: false)
    await workspace.refreshProjectAvailability()
    let restoredBeta = try #require(workspace.projectFolders.first { $0.path == beta.path })
    #expect(restoredBeta.existsOnDisk)
  }
}
