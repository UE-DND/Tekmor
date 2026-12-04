import Foundation
import TekmorCore
import Testing

@testable import Tekmor

@MainActor
struct FirmwareSizeWorkspaceTests {
  @Test func workspaceComputesFirmwareSizeDeltasAcrossConsecutiveBuilds() async throws {
    try #require(Workspace.isHostingAppTests)
    let suiteName = "app.tekmor.tests.\(UUID().uuidString)"
    let defaults = try #require(UserDefaults(suiteName: suiteName))
    defer { defaults.removePersistentDomain(forName: suiteName) }

    let dir = URL.temporaryDirectory.appendingPathComponent("TekmorDelta-\(UUID())")
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: dir) }
    try Data("cmake_minimum_required(VERSION 3.22)\nproject(Demo C)\n".utf8).write(
      to: dir.appendingPathComponent("CMakeLists.txt"))

    let workspace = Workspace(
      preferences: defaults, discoverSerial: { [] }, discoverProbes: { [] }, discoverDFU: { [] })
    try #require(workspace.acceptDrop([dir]))
    workspace.configuration.cmake.target = "App"

    let artifact = dir.appendingPathComponent("App.hex")
    func waitForByteCount(_ expected: Int) async throws {
      for _ in 0..<100 {
        if workspace.firmwareByteCount == expected { return }
        try await Task.sleep(for: .milliseconds(10))
      }
      Issue.record("Timed out waiting for firmwareByteCount == \(expected)")
    }

    try Data(makeSimpleHex(bytes: [1, 2, 3, 4]).utf8).write(to: artifact)
    workspace.receive(.builtArtifact(artifact, usage: nil))
    try await waitForByteCount(4)
    #expect(workspace.firmwareByteCount == 4)
    #expect(workspace.firmwareFlashDelta == nil)

    try Data(makeSimpleHex(bytes: [1, 2, 3, 4, 5, 6]).utf8).write(to: artifact)
    workspace.receive(.builtArtifact(artifact, usage: nil))
    try await waitForByteCount(6)
    #expect(workspace.firmwareByteCount == 6)
    #expect(workspace.firmwareFlashDelta == 2)
    #expect(workspace.formatSignedBytesDelta(2).hasPrefix("+"))

    try Data(makeSimpleHex(bytes: [1, 2]).utf8).write(to: artifact)
    workspace.receive(.builtArtifact(artifact, usage: nil))
    try await waitForByteCount(2)
    #expect(workspace.firmwareByteCount == 2)
    #expect(workspace.firmwareFlashDelta == -4)
    #expect(workspace.formatSignedBytesDelta(-4).hasPrefix("−"))
  }

  private func makeSimpleHex(bytes: [UInt8]) -> String {
    let count = UInt8(bytes.count)
    let sum = bytes.reduce(Int(count)) { $0 + Int($1) }
    let checksum = UInt8((0x100 - (sum & 0xFF)) & 0xFF)
    let payload = bytes.map { String(format: "%02X", $0) }.joined()
    let dataRecord = String(format: ":%02X000000%@%02X", count, payload, checksum)
    return ":020000040800F2\n\(dataRecord)\n:00000001FF\n"
  }
}
