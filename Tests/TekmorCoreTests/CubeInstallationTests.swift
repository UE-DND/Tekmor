import Foundation
import Testing

@testable import TekmorCore

@Test func installsCubeInCustomDirectoryAndPreservesSuccessfulInstallationOnFailure() async throws {
  let fixture = try await cubeArchiveFixture(body: "printf 'cube wrapper version: 0.10.3\\n'")
  defer { try? FileManager.default.removeItem(at: fixture.directory) }
  let root = fixture.directory.appendingPathComponent("custom tools directory")
  let installer = CubeInstallation(
    directory: root, archiveURL: fixture.archive, expectedDigest: fixture.sha256)
  try await installer.install()
  let installed = try #require(try installer.cli)
  #expect(try await installed.version() == "cube wrapper version: \(CubeInstallation.version)")
  let stamp = installer.executable.deletingLastPathComponent().deletingLastPathComponent()
    .appendingPathComponent(".tekmor.sha256")
  #expect(try String(contentsOf: stamp, encoding: .utf8) == fixture.sha256)

  let rejected = CubeInstallation(
    directory: root, archiveURL: fixture.archive, expectedDigest: String(repeating: "0", count: 64))
  await #expect(throws: TekmorError.self) { try await rejected.install() }
  let retained = try #require(try installer.cli)
  #expect(try await retained.version() == "cube wrapper version: \(CubeInstallation.version)")
  #expect(try String(contentsOf: stamp, encoding: .utf8) == fixture.sha256)
  let versions = root.appendingPathComponent("cube")
  #expect(
    try FileManager.default.contentsOfDirectory(atPath: versions.path) == [CubeInstallation.version]
  )
}

@Test func cancelledCubeInstallationLeavesNoPublishedOrPartialVersion() async throws {
  let fixture = try await cubeArchiveFixture(body: "printf 'probing\\n'; exec /bin/sleep 30")
  defer { try? FileManager.default.removeItem(at: fixture.directory) }
  let root = fixture.directory.appendingPathComponent("tools")
  let installer = CubeInstallation(
    directory: root, archiveURL: fixture.archive, expectedDigest: fixture.sha256)
  let (messages, stream) = AsyncStream<String>.makeStream()
  let task = Task { try await installer.install(log: { stream.yield($0) }) }
  for await message in messages where message.contains("probing") {
    task.cancel()
    stream.finish()
    break
  }
  await #expect(throws: CancellationError.self) { try await task.value }
  #expect(try installer.cli == nil)
  #expect(
    try FileManager.default.contentsOfDirectory(atPath: root.appendingPathComponent("cube").path)
      .isEmpty)
}

@Test func invalidInstallationStampIsReportedAsAnError() throws {
  let root = try makeTemporaryTestDirectory()
  defer { try? FileManager.default.removeItem(at: root) }
  let installer = CubeInstallation(directory: root)
  let stamp = installer.executable.deletingLastPathComponent().deletingLastPathComponent()
    .appendingPathComponent(".tekmor.sha256")
  try FileManager.default.createDirectory(at: stamp, withIntermediateDirectories: true)

  #expect(throws: CocoaError.self) { _ = try installer.cli }
}

private struct CubeArchiveFixture {
  let directory: URL
  let archive: URL
  let sha256: String
}

private func cubeArchiveFixture(body: String) async throws -> CubeArchiveFixture {
  let directory = try makeTemporaryTestDirectory()
  let payload = directory.appendingPathComponent("payload")
  let bin = payload.appendingPathComponent("bin")
  try FileManager.default.createDirectory(at: bin, withIntermediateDirectories: true)
  try writeExecutable(bin.appendingPathComponent("cube"), body: body)
  let archive = directory.appendingPathComponent("cube.bundle")
  let result = try await CommandRunner().run(
    URL(filePath: "/usr/bin/ditto"), ["-c", "-k", payload.path, archive.path])
  try result.requireSuccess("Creating CubeCLI test package")
  return CubeArchiveFixture(
    directory: directory, archive: archive, sha256: try CubeInstallation.digest(archive))
}
