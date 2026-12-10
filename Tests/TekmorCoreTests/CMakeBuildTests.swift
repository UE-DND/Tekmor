import Foundation
import Testing

@testable import TekmorCore

@MainActor
@Test func compilerVersionChangeSelectsANewBuildCache() async throws {
  let fixture = try WorkflowFixture()
  defer { fixture.remove() }
  let maker = CMakeBuild(cache: fixture.project.appendingPathComponent("cache"))
  let options = CMakeSettings(configurePreset: "Debug")
  let first = try await maker.configure(
    project: fixture.project, options: options, cli: fixture.cube)
  try addMockCompilerVersion(in: fixture.project, version: "2.0")
  let second = try await maker.configure(
    project: fixture.project, options: options, cli: fixture.cube)
  #expect(first.directory != second.directory)
}

@MainActor
@Test(arguments: ["CMakeLists.txt", "cmake/targets.cmake"])
func cachedSelectionRefreshesWhenConfigureInputChanges(path: String) async throws {
  let fixture = try WorkflowFixture()
  defer { fixture.remove() }
  let builder = CMakeBuild(cache: fixture.project.appendingPathComponent("cache"))
  let options = CMakeSettings(configurePreset: "Debug")
  let initial = try await builder.configure(
    project: fixture.project, options: options, cli: fixture.cube)
  #expect(initial.targets == ["Blink"])

  let input = fixture.project.appending(path: path)
  let date = try #require(
    input.resourceValues(forKeys: [.contentModificationDateKey])
      .contentModificationDate)
  try "# Changed contents with identical modification date\n".write(
    to: input, atomically: false, encoding: .utf8)
  try FileManager.default.setAttributes([.modificationDate: date], ofItemAtPath: input.path)
  try Data().write(to: fixture.project.appendingPathComponent("multiple-targets"))
  let refreshed = try await builder.configure(
    project: fixture.project, options: options, cli: fixture.cube, preferCached: true)
  #expect(refreshed.directory == initial.directory)
  #expect(refreshed.targets == ["Blink", "Other"])
}

@MainActor
@Test func cachedSelectionReconfiguresWithConfigureDependentGlobs() async throws {
  let fixture = try WorkflowFixture()
  defer { fixture.remove() }
  let builder = CMakeBuild(cache: fixture.project.appendingPathComponent("cache"))
  let options = CMakeSettings(configurePreset: "Debug")
  try Data().write(to: fixture.project.appendingPathComponent("configure-dependent-glob"))
  let initial = try await builder.configure(
    project: fixture.project, options: options, cli: fixture.cube)
  #expect(initial.targets == ["Blink"])

  try Data().write(to: fixture.project.appendingPathComponent("multiple-targets"))
  let refreshed = try await builder.configure(
    project: fixture.project, options: options, cli: fixture.cube, preferCached: true)
  #expect(refreshed.targets == ["Blink", "Other"])
}

@MainActor
@Test func cachedSelectionReusesCMakeReplyAndCleanupIsScopedToProject() async throws {
  let fixture = try WorkflowFixture()
  defer { fixture.remove() }
  let other = try WorkflowFixture()
  defer { other.remove() }
  let maker = CMakeBuild(cache: fixture.project.appendingPathComponent("cache"))
  let options = CMakeSettings(configurePreset: "Debug")
  let initial = try await maker.configure(
    project: fixture.project, options: options, cli: fixture.cube)
  let originalOwner = initial.directory.appendingPathComponent(".tekmor-project")
  try FileManager.default.removeItem(at: originalOwner)
  let existingCache = initial.directory.appendingPathComponent("CMakeCache.txt")
  try "CMAKE_HOME_DIRECTORY:INTERNAL=\(fixture.project.resolvingSymlinksInPath().path)\n".write(
    to: existingCache, atomically: true, encoding: .utf8)
  try Data().write(to: fixture.project.appendingPathComponent("multiple-targets"))
  let configuration = ProjectConfiguration()
  let cached = try #require(
    try await maker.discoverTargets(
      in: fixture.project, configuration: configuration, cli: fixture.cube, mode: .preferCached,
      didListPresets: { _, _ in }))
  #expect(cached.directory == initial.directory)
  #expect(cached.targets == ["Blink"])
  let fresh = try #require(
    try await maker.discoverTargets(
      in: fixture.project, configuration: configuration, cli: fixture.cube, mode: .fresh,
      didListPresets: { _, _ in }))
  #expect(fresh.directory == initial.directory)
  #expect(fresh.targets == ["Blink", "Other"])
  #expect((try fixture.commands()).contains("cmake --fresh "))
  let another = try await maker.configure(project: other.project, options: options, cli: other.cube)
  try maker.cleanCache(for: fixture.project)
  #expect(!FileManager.default.fileExists(atPath: initial.directory.path))
  #expect(FileManager.default.fileExists(atPath: another.directory.path))
}

@MainActor
@Test func rejectingAnExternalToolchainPathLeavesTheBuildCacheUntouched() async throws {
  let fixture = try WorkflowFixture()
  defer { fixture.remove() }
  let cache = fixture.project.appendingPathComponent("cache")
  let builder = CMakeBuild(cache: cache)
  await #expect(throws: TekmorError.self) {
    try await builder.configure(
      project: fixture.project, options: CMakeSettings(toolchainFile: "../external.cmake"),
      cli: fixture.cube)
  }
  #expect(!FileManager.default.fileExists(atPath: cache.path))
}

@Test func nonPresetCMakeBuildUsesSelectedBuildTypeAndDistinctCacheDirectories() async throws {
  let root = URL.temporaryDirectory.appendingPathComponent("TekmorBuildType-\(UUID())")
  let project = root.appendingPathComponent("project")
  let cache = root.appendingPathComponent("cache")
  let gccDir = root.appendingPathComponent("gcc/bin")
  let cmakeDir = root.appendingPathComponent("cmake/bin")
  let ninjaDir = root.appendingPathComponent("ninja/bin")
  try FileManager.default.createDirectory(at: project, withIntermediateDirectories: true)
  try FileManager.default.createDirectory(at: gccDir, withIntermediateDirectories: true)
  try FileManager.default.createDirectory(at: cmakeDir, withIntermediateDirectories: true)
  try FileManager.default.createDirectory(at: ninjaDir, withIntermediateDirectories: true)
  defer { try? FileManager.default.removeItem(at: root) }

  try Data("# toolchain\n".utf8).write(to: project.appendingPathComponent("arm-gcc.cmake"))
  try Data("# project\n".utf8).write(to: project.appendingPathComponent("CMakeLists.txt"))
  let gcc = gccDir.appendingPathComponent("arm-none-eabi-gcc")
  let gxx = gccDir.appendingPathComponent("arm-none-eabi-g++")
  let cmake = cmakeDir.appendingPathComponent("cmake")
  let ninja = ninjaDir.appendingPathComponent("ninja")
  for tool in [gcc, gxx, cmake, ninja] {
    try Data("#!/bin/sh\nprintf '1.0\\n'\n".utf8).write(to: tool)
    try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: tool.path)
  }

  let bundlesJSON = """
    [
      {"path":"\(root.appendingPathComponent("cmake").path)","details":{"name":"cmake","version":"1.0","platform":"all"}},
      {"path":"\(root.appendingPathComponent("ninja").path)","details":{"name":"ninja","version":"1.0","platform":"all"}},
      {"path":"\(root.appendingPathComponent("gcc").path)","details":{"name":"gnu-tools-for-stm32","version":"1.0","platform":"all"}}
    ]
    """
  try Data(bundlesJSON.utf8).write(to: root.appendingPathComponent("bundles.json"))

  let cube = root.appendingPathComponent("cube")
  let script = #"""
    #!/bin/sh
    root=$(/usr/bin/dirname "$0")
    printf '%s\n' "$*" >> "$root/commands"
    case "$*" in
      '--version') printf 'Mock CubeCLI\n' ;;
      '--json bundle list') /bin/cat "$root/bundles.json" ;;
      '--json --resolve '*) printf '{"command":["%s/cmake/bin/cmake"],"bundle":{"name":"cmake","version":"1.0"}}\n' "$root" ;;
      'cmake '*)
        while [ "$1" != -B ]; do [ "$#" -gt 0 ] || exit 3; shift; done
        reply="$2/.cmake/api/v1/reply"
        /bin/mkdir -p "$reply"
        printf '%s' '{"cmake":{"generator":{"name":"Ninja"}},"reply":{"codemodel-v2":{"jsonFile":"model.json"},"toolchains-v1":{"jsonFile":"toolchains.json"},"cmakeFiles-v1":{"jsonFile":"inputs.json"}}}' > "$reply/index-test.json"
        printf '{"version":{"minor":1},"inputs":[{"path":"CMakeLists.txt"}],"globsDependent":[]}' > "$reply/inputs.json"
        printf '{"toolchains":[{"language":"C","compiler":{"path":"%s/gcc/bin/arm-none-eabi-gcc"}}]}\n' "$root" > "$reply/toolchains.json"
        printf '%s' '{"configurations":[{"targets":[{"name":"App","jsonFile":"target.json"}]}]}' > "$reply/model.json"
        printf '%s' '{"type":"EXECUTABLE","artifacts":[{"path":"App.elf"}]}' > "$reply/target.json" ;;
      *) exit 4 ;;
    esac
    """#
  try Data(script.utf8).write(to: cube)
  try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: cube.path)

  let builder = CMakeBuild(cache: cache)
  let cli = CubeCLI(executable: cube)
  let debugSelection = try await builder.configure(
    project: project,
    options: CMakeSettings(toolchainFile: "arm-gcc.cmake", buildType: .debug),
    cli: cli)
  let releaseSelection = try await builder.configure(
    project: project,
    options: CMakeSettings(toolchainFile: "arm-gcc.cmake", buildType: .release),
    cli: cli)
  #expect(debugSelection.directory != releaseSelection.directory)

  let logged = try String(contentsOf: root.appendingPathComponent("commands"), encoding: .utf8)
  #expect(logged.contains("-DCMAKE_BUILD_TYPE=Debug"))
  #expect(logged.contains("-DCMAKE_BUILD_TYPE=Release"))
}
