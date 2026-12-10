import CryptoKit
import Foundation

public struct BuildSelection: Sendable {
  public let targets: [String]
  public let directory: URL
  fileprivate let artifacts: [String: URL]
  fileprivate let project: URL
  fileprivate let cli: CubeCLI
}

public struct CMakeBuild: Sendable {
  /// How a target scan uses the project's cached CMake configuration.
  public enum ConfigureMode: Sendable {
    /// Use an up-to-date file API reply when available.
    case preferCached
    /// Run CMake configure before reading the file API reply.
    case normal
    /// Run CMake with `--fresh` before reading the file API reply.
    case fresh
  }

  public static let defaultCache = URL.cachesDirectory.appendingPathComponent(
    "Tekmor/Builds", isDirectory: true)
  private static let presetFilenames = ["CMakePresets.json", "CMakeUserPresets.json"]
  static var missingToolchain: TekmorError {
    TekmorError(
      TekmorLocalization.core(
        .init(
          "core.cmake.missingPresetAndToolchain",
          defaultValue:
            "This project has no configure presets. Select a CMake toolchain file inside the project.",
          bundle: .atURL(Bundle.module.bundleURL))))
  }

  private let cache: URL

  public init(cache: URL = Self.defaultCache) {
    self.cache = cache
  }

  public static func sortedPresets(_ names: [String]) -> [String] {
    Set(names).sorted { left, right in
      if (left == "Debug") != (right == "Debug") { return left == "Debug" }
      return left.localizedStandardCompare(right) == .orderedAscending
    }
  }

  /// Returns sorted preset names and the requested preset, or the first preset when default
  /// selection is allowed and no preset or toolchain file was chosen.
  public static func selectPreset(
    from names: [String], options: CMakeSettings, chooseDefault: Bool
  ) -> (names: [String], selected: String?) {
    let names = sortedPresets(names)
    let defaultPreset = chooseDefault && options.toolchainFile == nil ? names.first : nil
    return (names, options.configurePreset ?? defaultPreset)
  }

  /// Keeps an available target. Selects the sole target with no saved choice, or when
  /// replacing a missing saved choice is allowed.
  public static func selectTarget(
    _ selected: String?, from targets: [String], replaceMissing: Bool
  ) -> String? {
    if let selected, targets.contains(selected) { return selected }
    guard targets.count == 1, selected == nil || replaceMissing else { return nil }
    return targets.first
  }

  /// Lists presets, validates the resolved project configuration and discovers its executable targets.
  /// Publishes the choices on the caller's actor before reporting an unavailable saved preset.
  /// Returns nil when the project still needs a preset or toolchain file.
  public func discoverTargets(
    in project: URL, configuration: ProjectConfiguration, cli: CubeCLI, mode: ConfigureMode,
    chooseDefaultPreset: Bool = true, log: @escaping ToolLog = { _ in },
    isolation: isolated (any Actor)? = #isolation,
    didListPresets: ([String], String?) -> Void, willConfigure: () -> Void = {}
  ) async throws -> BuildSelection? {
    let names = try await presets(in: project, cli: cli)
    try Task.checkCancellation()
    let presets = Self.selectPreset(
      from: names, options: configuration.cmake, chooseDefault: chooseDefaultPreset)
    didListPresets(presets.names, presets.selected)
    var resolved = configuration
    resolved.cmake.configurePreset = presets.selected
    try resolved.cmake.validateConfigurePreset(in: presets.names)
    try resolved.validate()
    guard resolved.cmake.configurePreset != nil || resolved.cmake.toolchainFile != nil else {
      return nil
    }
    willConfigure()
    return try await configure(
      project: project, options: resolved.cmake, cli: cli, fresh: mode == .fresh,
      preferCached: mode == .preferCached, log: log)
  }

  public func presets(in project: URL, cli: CubeCLI) async throws -> [String] {
    let manager = FileManager.default
    guard
      Self.presetFilenames.contains(where: {
        manager.fileExists(atPath: project.appendingPathComponent($0).path)
      })
    else { return [] }
    let result = try await cli.run(["cmake", "--list-presets=configure"], in: project)
    try result.requireSuccess(
      TekmorLocalization.core(
        .init(
          "core.cmake.opListPresets", defaultValue: "Listing CMake configure presets",
          bundle: .atURL(Bundle.module.bundleURL))))
    return result.output.split(whereSeparator: \.isNewline).compactMap { line in
      let trimmed = line.trimmingCharacters(in: .whitespaces)
      guard trimmed.first == "\"" else { return nil }
      return trimmed.dropFirst().split(separator: "\"", maxSplits: 1).first.map(String.init)
    }
  }

  public func configure(
    project: URL, options: CMakeSettings, cli: CubeCLI, fresh: Bool = false,
    preferCached: Bool = false, log: @escaping ToolLog = { _ in }
  ) async throws -> BuildSelection {
    let files = FileManager.default
    let project = project.resolvingSymlinksInPath()
    let toolchain: URL?
    if options.configurePreset != nil {
      toolchain = nil
    } else {
      guard let path = options.toolchainFile, ProjectConfiguration.isRelative(path) else {
        throw Self.missingToolchain
      }
      toolchain = project.appendingPathComponent(path)
    }
    let runtime = try await cli.buildRuntime()
    let directory = try await buildDirectory(
      project: project, options: options, toolchain: toolchain, runtime: runtime)
    try Task.checkCancellation()
    let reply = directory.appendingPathComponent(".cmake/api/v1/reply")
    let query = directory.appendingPathComponent(".cmake/api/v1/query")
    let inputStamp = reply.appendingPathComponent(".tekmor-inputs")
    let root = cache.resolvingSymlinksInPath().standardizedFileURL
    guard
      directory.resolvingSymlinksInPath().standardizedFileURL.path
        == root.appendingPathComponent(directory.lastPathComponent).path,
      isContained(query, in: directory),
      isContained(reply, in: directory)
    else {
      throw TekmorError(
        TekmorLocalization.core(
          .init(
            "core.cmake.invalidCacheDirectory",
            defaultValue: "Tekmor’s build cache directory is invalid.",
            bundle: .atURL(Bundle.module.bundleURL))))
    }
    if preferCached, !fresh, try Self.cachedProjectPath(in: directory) == project.path {
      do {
        let cachedStamp = try Data(contentsOf: inputStamp)
        if let index = try fileAPIIndex(in: reply),
          try inputFingerprint(for: index, in: reply, project: project) == cachedStamp
        {
          return try selection(
            from: index.model, in: reply, project: project, directory: directory, runtime: runtime)
        }
      } catch is DecodingError {
        // CMake can regenerate a malformed cached reply.
      } catch let error as NSError where Self.isMissingFile(error) {
        // A cache file or a project input may have been removed since configure.
      }
    }
    try Task.checkCancellation()
    try files.createDirectory(at: query, withIntermediateDirectories: true)
    try Data(project.path.utf8).write(
      to: directory.appendingPathComponent(Self.ownershipFile), options: .atomic)
    for request in ["codemodel-v2", "toolchains-v1", "cmakeFiles-v1"] {
      try Data().write(to: query.appendingPathComponent(request), options: .atomic)
    }
    // Each successful configure must produce a new response for this query.
    if files.fileExists(atPath: reply.path) { try files.removeItem(at: reply) }

    var args = ["-S", project.path, "-B", directory.path]
    if let gcc = runtime.gcc {
      args += [
        "-DARM_GNU_ROOT:PATH=\(gcc.deletingLastPathComponent().deletingLastPathComponent().path)",
        "-DARM_GNU_GCC:FILEPATH=\(gcc.path)",
      ]
    }
    if let preset = options.configurePreset {
      args.insert(contentsOf: ["--preset", preset], at: 0)
    } else if let toolchain {
      args += [
        "-G", "Ninja", "--toolchain", toolchain.path,
        "-DCMAKE_BUILD_TYPE=\(options.buildType.rawValue)",
      ]
    }
    let configureArgs = ["cmake"] + (fresh ? ["--fresh"] : []) + args
    let configureStarted = Date.now
    let result = try await runtime.cli.run(configureArgs, in: project, log: log)
    try result.requireSuccess(
      TekmorLocalization.core(
        .init(
          "core.cmake.opConfigure", defaultValue: "Configuring CMake",
          bundle: .atURL(Bundle.module.bundleURL))))
    var index = try requireFileAPIIndex(in: reply)
    if index.model.cmake.generator.name == "Unix Makefiles" {
      try files.removeItem(at: reply)
      let configured = try await runtime.cli.run(
        ["cmake"] + args + ["-DCMAKE_MAKE_PROGRAM:FILEPATH=/usr/bin/make"], in: project, log: log)
      try configured.requireSuccess(
        TekmorLocalization.core(
          .init(
            "core.cmake.opConfigure", defaultValue: "Configuring CMake",
            bundle: .atURL(Bundle.module.bundleURL))))
      index = try requireFileAPIIndex(in: reply)
    }
    let selection = try selection(
      from: index.model, in: reply, project: project, directory: directory, runtime: runtime)
    if isContained(reply, in: directory),
      let stamp = try inputFingerprint(
        for: index, in: reply, project: project, unchangedSince: configureStarted)
    {
      try stamp.write(to: inputStamp, options: .atomic)
    }
    try Task.checkCancellation()
    return selection
  }

  private func fileAPIIndex(in reply: URL) throws -> (name: String, model: Index)? {
    let files = try FileManager.default.contentsOfDirectory(
      at: reply, includingPropertiesForKeys: nil)
    guard
      let name = files.map(\.lastPathComponent).sorted(by: >).first(where: {
        $0.hasPrefix("index-") && $0.hasSuffix(".json")
      })
    else { return nil }
    return (name, try load(Index.self, at: jsonFile(name, in: reply)))
  }

  private func requireFileAPIIndex(in reply: URL) throws -> (name: String, model: Index) {
    guard let index = try fileAPIIndex(in: reply) else {
      throw TekmorError(
        TekmorLocalization.core(
          .init(
            "core.cmake.missingFileAPI",
            defaultValue: "CMake did not generate a File API target index.",
            bundle: .atURL(Bundle.module.bundleURL))))
    }
    return index
  }

  private func inputFingerprint(
    for index: (name: String, model: Index), in reply: URL, project: URL,
    unchangedSince: Date? = nil
  ) throws -> Data? {
    guard let reference = index.model.reply["cmakeFiles-v1"] else { return nil }
    let model = try load(ConfigureInputs.self, at: jsonFile(reference.jsonFile, in: reply))
    // Let CMake expand configure-dependent globs and resolve included presets.
    guard model.version.minor >= 1, model.globsDependent?.isEmpty != false,
      !model.inputs.isEmpty, try !usesIncludedPresets(in: project)
    else { return nil }

    var fingerprint = SHA256()
    fingerprint.update(data: Data(index.name.utf8))
    for input in model.inputs {
      try Task.checkCancellation()
      let url =
        input.path.hasPrefix("/") ? URL(filePath: input.path) : project.appending(path: input.path)
      let file = url.resolvingSymlinksInPath()
      do {
        let values = try file.resourceValues(forKeys: [
          .isRegularFileKey, .contentModificationDateKey,
        ])
        guard values.isRegularFile == true else { return nil }
        if let unchangedSince, input.isGenerated != true {
          guard let modified = values.contentModificationDate, modified <= unchangedSince else {
            return nil
          }
        }
        let digest = try CubeInstallation.digest(file)
        fingerprint.update(data: Data("\0\(file.path)\0\(digest)".utf8))
      } catch let error as NSError where Self.isMissingFile(error) {
        // An input removed during configure makes the reply unsuitable for reuse.
        return nil
      }
    }
    return Data(fingerprint.finalize())
  }

  private func usesIncludedPresets(in project: URL) throws -> Bool {
    for filename in Self.presetFilenames {
      let file = project.appendingPathComponent(filename)
      if FileManager.default.fileExists(atPath: file.path),
        try load(PresetIncludes.self, at: file).include?.isEmpty == false
      {
        return true
      }
    }
    return false
  }

  private func selection(
    from index: Index, in reply: URL, project: URL, directory: URL, runtime: CubeBuildRuntime
  ) throws -> BuildSelection {
    let generator = index.cmake.generator.name
    guard ["Unix Makefiles", "Ninja"].contains(generator) else {
      throw TekmorError(
        TekmorLocalization.core(
          .init(
            "core.cmake.unsupportedGenerator",
            defaultValue: "This preset uses \(generator). Select a Unix Makefiles or Ninja preset.",
            bundle: .atURL(Bundle.module.bundleURL))))
    }
    guard let toolchains = index.reply["toolchains-v1"] else {
      throw TekmorError(
        TekmorLocalization.core(
          .init(
            "core.cmake.missingToolchains",
            defaultValue: "CMake did not return the selected compiler information.",
            bundle: .atURL(Bundle.module.bundleURL))))
    }
    try validateCompilers(
      at: try jsonFile(toolchains.jsonFile, in: reply), bundles: runtime.bundles)
    guard let codemodel = index.reply["codemodel-v2"] else {
      throw TekmorError(
        TekmorLocalization.core(
          .init(
            "core.cmake.missingCodeModel", defaultValue: "Failed to read CMake codemodel v2.",
            bundle: .atURL(Bundle.module.bundleURL))))
    }
    let model = try load(CodeModel.self, at: try jsonFile(codemodel.jsonFile, in: reply))
    var artifacts: [String: URL] = [:]
    for target in model.configurations.first?.targets ?? [] {
      let definition = try load(Target.self, at: try jsonFile(target.jsonFile, in: reply))
      if definition.type == "EXECUTABLE", let artifact = definition.artifacts?.first {
        let path = URL(filePath: artifact.path, relativeTo: directory).absoluteURL
        guard isContained(path, in: directory) else {
          throw TekmorError(
            TekmorLocalization.core(
              .init(
                "core.cmake.artifactOutsideBuildDir",
                defaultValue:
                  "The output file for target “\(target.name)” is outside Tekmor’s build directory.",
                bundle: .atURL(Bundle.module.bundleURL))))
        }
        artifacts[target.name] = path
      }
    }
    guard !artifacts.isEmpty else {
      throw TekmorError(
        TekmorLocalization.core(
          .init(
            "core.cmake.noExecutableTargets",
            defaultValue: "This CMake configuration contains no executable firmware targets.",
            bundle: .atURL(Bundle.module.bundleURL))))
    }
    return BuildSelection(
      targets: artifacts.keys.sorted(), directory: directory, artifacts: artifacts,
      project: project, cli: runtime.cli)
  }

  private static let ownershipFile = ".tekmor-project"

  private static func cachedProjectPath(in directory: URL) throws -> String? {
    let marker = directory.appendingPathComponent(ownershipFile)
    do {
      let path = try String(contentsOf: marker, encoding: .utf8)
      if !path.isEmpty { return path }
    } catch let error as NSError where isMissingFile(error) {
      // An interrupted configure may still have CMake's own ownership record.
    }
    let cache = directory.appendingPathComponent("CMakeCache.txt")
    do {
      let contents = try String(contentsOf: cache, encoding: .utf8)
      let prefix = "CMAKE_HOME_DIRECTORY:INTERNAL="
      return contents.split(whereSeparator: \.isNewline).first(where: { $0.hasPrefix(prefix) })
        .map { String($0.dropFirst(prefix.count)) }
    } catch let error as NSError where isMissingFile(error) {
      return nil
    }
  }

  private static func isMissingFile(_ error: NSError) -> Bool {
    error.domain == NSCocoaErrorDomain
      && [NSFileReadNoSuchFileError, NSFileNoSuchFileError].contains(error.code)
  }

  /// Removes identified build directories belonging to this project from Tekmor's cache.
  public func cleanCache(for project: URL) throws {
    let files = FileManager.default
    let root = cache.resolvingSymlinksInPath().standardizedFileURL
    let path = project.resolvingSymlinksInPath().standardizedFileURL.path
    let directories: [URL]
    do {
      directories = try files.contentsOfDirectory(
        at: root, includingPropertiesForKeys: [.isDirectoryKey, .isSymbolicLinkKey])
    } catch let error as NSError where Self.isMissingFile(error) {
      return
    }
    for directory in directories {
      try Task.checkCancellation()
      guard directory.lastPathComponent.wholeMatch(of: /^[a-f0-9]{64}$/) != nil else { continue }
      let values = try directory.resourceValues(forKeys: [.isDirectoryKey, .isSymbolicLinkKey])
      guard
        values.isDirectory == true, values.isSymbolicLink != true,
        try Self.cachedProjectPath(in: directory) == path
      else { continue }
      try files.removeItem(at: directory)
    }
  }

  public func build(
    _ target: String, selection: BuildSelection, log: @escaping ToolLog = { _ in }
  ) async throws -> URL {
    guard !target.hasPrefix("-"), let artifact = selection.artifacts[target] else {
      throw TekmorError(
        TekmorLocalization.core(
          .init(
            "core.cmake.selectTarget",
            defaultValue: "Select a firmware target from the current CMake configuration.",
            bundle: .atURL(Bundle.module.bundleURL))))
    }
    let result = try await selection.cli.run(
      [
        "cmake", "--build", selection.directory.path, "--target", target, "--parallel",
        String(min(8, ProcessInfo.processInfo.activeProcessorCount)),
      ],
      in: selection.project, log: log
    )
    try result.requireSuccess(
      TekmorLocalization.core(
        .init(
          "core.cmake.opBuild", defaultValue: "Building \(target)",
          bundle: .atURL(Bundle.module.bundleURL))))
    do {
      if isContained(artifact, in: selection.directory),
        try artifact.resourceValues(forKeys: [.isRegularFileKey]).isRegularFile == true
      {
        return artifact
      }
    } catch let error as NSError where Self.isMissingFile(error) {
      // CMake can report success without producing the expected file.
    }
    throw TekmorError(
      TekmorLocalization.core(
        .init(
          "core.cmake.artifactNotFound",
          defaultValue: "ELF file for target “\(target)” not found.",
          bundle: .atURL(Bundle.module.bundleURL))))
  }

  private func buildDirectory(
    project: URL, options: CMakeSettings, toolchain: URL?, runtime: CubeBuildRuntime
  ) async throws -> URL {
    var identity = [
      project.path, options.configurePreset ?? "", options.toolchainFile ?? "",
      options.configurePreset == nil ? options.buildType.rawValue : "",
      runtime.cli.executable.path, try await runtime.cli.version(),
    ]
    let resolved = try await runtime.cli.resolve("cmake")
    let parsed = try JSONSerialization.jsonObject(with: resolved)
    let canonical = try JSONSerialization.data(withJSONObject: parsed, options: [.sortedKeys])
    identity.append(String(decoding: canonical, as: UTF8.self))
    identity += runtime.bundles.map { "\($0.id)|\($0.path?.path ?? "")" }
    identity += try await buildProgramIdentity(environment: runtime.cli.processEnvironment)
    for path in Self.presetFilenames {
      let file = project.appendingPathComponent(path)
      if FileManager.default.fileExists(atPath: file.path) {
        identity.append(try CubeInstallation.digest(file))
      }
    }
    if let toolchain {
      do {
        identity.append(try CubeInstallation.digest(toolchain))
      } catch let error as NSError where Self.isMissingFile(error) {
        let path = options.toolchainFile ?? toolchain.lastPathComponent
        throw TekmorError(
          TekmorLocalization.core(
            .init(
              "core.cmake.toolchainNotFound",
              defaultValue: "CMake toolchain file “\(path)” not found.",
              bundle: .atURL(Bundle.module.bundleURL))))
      }
    }
    let key = SHA256.hash(data: Data(identity.joined(separator: "\0").utf8)).map {
      String(format: "%02x", $0)
    }.joined()
    return cache.appendingPathComponent(key, isDirectory: true)
  }

  private func buildProgramIdentity(environment: [String: String]) async throws -> [String] {
    let directories = (environment["PATH"] ?? "").split(separator: ":").map(String.init)
    var identity: [String] = []
    for name in ["make", "ninja"] {
      let candidates =
        name == "make"
        ? [URL(filePath: "/usr/bin/make")]
        : directories.map { URL(filePath: $0).appendingPathComponent(name) }
      guard
        let executable = try candidates.first(where: {
          guard FileManager.default.isExecutableFile(atPath: $0.path) else { return false }
          return try $0.resolvingSymlinksInPath().resourceValues(forKeys: [.isRegularFileKey])
            .isRegularFile == true
        })
      else { continue }
      let result = try await CommandRunner().run(
        executable, ["--version"], environment: environment, timeout: .seconds(10))
      // The system Make shim can exist without the optional Command Line Tools.
      if name == "make", !result.succeeded { continue }
      try result.requireSuccess(name)
      identity += [name, executable.resolvingSymlinksInPath().path, result.output]
    }
    return identity
  }

  private func validateCompilers(at file: URL, bundles: [CubeBundle]) throws {
    let model = try load(Toolchains.self, at: file)
    let paths = model.toolchains.compactMap { $0.compiler?.path }
    guard !paths.isEmpty else {
      throw TekmorError(
        TekmorLocalization.core(
          .init(
            "core.cmake.compilerMissing", defaultValue: "CMake did not select a C compiler.",
            bundle: .atURL(Bundle.module.bundleURL))))
    }
    guard
      paths.allSatisfy({ path in
        bundles.contains { bundle in
          guard let root = bundle.path else { return false }
          return isContained(URL(filePath: path), in: root)
        }
      })
    else {
      throw TekmorError(
        TekmorLocalization.core(
          .init(
            "core.cmake.compilerOutsideCube",
            defaultValue:
              "The project compiler is outside Tekmor’s managed toolchains. Check the preset and toolchain file.",
            bundle: .atURL(Bundle.module.bundleURL))))
    }
  }

  private func isContained(_ url: URL, in directory: URL) -> Bool {
    url.resolvingSymlinksInPath().path.hasPrefix(directory.resolvingSymlinksInPath().path + "/")
  }

  private func jsonFile(_ filename: String, in directory: URL) throws -> URL {
    let url = directory.appendingPathComponent(filename)
    guard isContained(url, in: directory) else {
      throw TekmorError(
        TekmorLocalization.core(
          .init(
            "core.cmake.fileAPIOutsideDir",
            defaultValue: "The CMake File API reply references a file outside the build directory.",
            bundle: .atURL(Bundle.module.bundleURL))))
    }
    return url
  }

  private func load<T: Decodable>(_ type: T.Type, at url: URL) throws -> T {
    try JSONDecoder().decode(type, from: Data(contentsOf: url))
  }

  private struct Reference: Decodable { let jsonFile: String }
  private struct Index: Decodable {
    struct CMake: Decodable {
      struct Generator: Decodable { let name: String }
      let generator: Generator
    }
    let cmake: CMake
    let reply: [String: Reference]
  }
  private struct ConfigureInputs: Decodable {
    struct Version: Decodable { let minor: Int }
    struct Input: Decodable {
      let path: String
      let isGenerated: Bool?
    }
    struct Glob: Decodable { let expression: String }
    let version: Version
    let inputs: [Input]
    let globsDependent: [Glob]?
  }
  private struct PresetIncludes: Decodable { let include: [String]? }

  private struct CodeModel: Decodable {
    struct Configuration: Decodable {
      struct Target: Decodable {
        let name: String
        let jsonFile: String
      }
      let targets: [Target]
    }
    let configurations: [Configuration]
  }
  private struct Target: Decodable {
    struct Artifact: Decodable { let path: String }
    let type: String
    let artifacts: [Artifact]?
  }
  private struct Toolchains: Decodable {
    struct Toolchain: Decodable {
      struct Compiler: Decodable { let path: String? }
      let compiler: Compiler?
    }
    let toolchains: [Toolchain]
  }
}
