import Foundation
import Testing

@testable import TekmorCore

@Test func cubeCLIDefaultsWorkingDirectoryToToolRootInsteadOfHome() async throws {
  let root = try makeTemporaryTestDirectory()
  defer { try? FileManager.default.removeItem(at: root) }
  let bin = root.appendingPathComponent("cube/0.10.3/bin", isDirectory: true)
  try FileManager.default.createDirectory(at: bin, withIntermediateDirectories: true)
  let tool = bin.appendingPathComponent("cube")
  try writeExecutable(tool, body: "pwd")

  let withToolRoot = CubeCLI(executable: tool, directory: root)
  let rootResult = try await withToolRoot.run(["--version"])
  #expect(
    URL(filePath: rootResult.output.trimmingCharacters(in: .whitespacesAndNewlines))
      .resolvingSymlinksInPath().path == root.resolvingSymlinksInPath().path)

  let withoutToolRoot = CubeCLI(executable: tool)
  let binResult = try await withoutToolRoot.run(["--version"])
  #expect(
    URL(filePath: binResult.output.trimmingCharacters(in: .whitespacesAndNewlines))
      .resolvingSymlinksInPath().path == bin.resolvingSymlinksInPath().path)
}
