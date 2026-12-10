import Darwin
import Foundation

public struct CubeBundle: Identifiable, Equatable, Sendable {
  public let name: String
  public let version: String
  public let platform: String
  public let path: URL?
  public let installed: Bool
  public var id: String { "\(name)@\(version):\(platform)" }

  public init(name: String, version: String, platform: String, path: URL? = nil, installed: Bool) {
    self.name = name
    self.version = version
    self.platform = platform
    self.path = path
    self.installed = installed
  }
}

public struct SystemToolStatus: Equatable, Sendable {
  public let name: String
  public let path: URL
  public let version: String?
  public let available: Bool
  public let detail: String?

  public init(
    name: String, path: URL, version: String? = nil, available: Bool, detail: String? = nil
  ) {
    self.name = name
    self.path = path
    self.version = version
    self.available = available
    self.detail = detail
  }
}

/// An installable version listed by the STM32CubeCLI registry.
public struct CubeOnlineBundle: Equatable, Sendable {
  /// Component identifier used in bundle commands.
  public let name: String
  /// Exact version to request when installing this component.
  public let version: String
  /// Platform identifier supplied by the registry.
  public let platform: String
  /// Download size in bytes, when the registry reports it.
  public let packedSize: Int64?
}

/// The managed tools currently available to Tekmor.
public struct CubeToolStatus: Equatable, Sendable {
  public let buildBundles: [CubeBundle]
  public let programmerBundles: [CubeBundle]
  /// The usable previous version of each managed component that can be restored now.
  public let previousBundles: [CubeBundle]
  /// Installed versions eligible for cleanup after protecting the active and previous versions.
  public let obsoleteBundles: [CubeBundle]
  public let buildIssue: String?
  public let programmerIssue: String?
  public let systemMake: SystemToolStatus

  /// Creates a snapshot of installed tools and their local version history.
  public init(
    buildBundles: [CubeBundle], programmerBundles: [CubeBundle],
    previousBundles: [CubeBundle] = [],
    obsoleteBundles: [CubeBundle] = [], buildIssue: String?,
    programmerIssue: String?, systemMake: SystemToolStatus
  ) {
    self.buildBundles = buildBundles
    self.programmerBundles = programmerBundles
    self.previousBundles = previousBundles
    self.obsoleteBundles = obsoleteBundles
    self.buildIssue = buildIssue
    self.programmerIssue = programmerIssue
    self.systemMake = systemMake
  }
}

struct CubeBuildRuntime: Sendable {
  let cli: CubeCLI
  let gcc: URL?
  let bundles: [CubeBundle]
}

extension CubeCLI {
  public static let defaultBuildNames = ["cmake", "gnu-tools-for-stm32", "ninja"]
  public static let programmerBundleName = "programmer"
  private static let managedBundleNames = defaultBuildNames + [programmerBundleName]

  public static var defaultBuildBundles: [CubeBundle] {
    defaultBuildNames.map {
      CubeBundle(name: $0, version: "", platform: hostPlatform, installed: false)
    }
  }

  public static var defaultProgrammerBundles: [CubeBundle] {
    [CubeBundle(name: programmerBundleName, version: "", platform: hostPlatform, installed: false)]
  }

  /// Checks the system Make shim without substituting a different build tool.
  public static func detectSystemMake(
    environment: [String: String] = ProcessInfo.processInfo.environment
  ) async throws -> SystemToolStatus {
    let path = URL(filePath: "/usr/bin/make")
    let make = try await CommandRunner().run(
      path, ["--version"], environment: environment, timeout: .seconds(10))
    if make.succeeded {
      let firstLine =
        make.output.split(whereSeparator: \.isNewline).first
        .map { String($0).trimmingCharacters(in: .whitespacesAndNewlines) }
      let version = firstLine.map { line in
        let prefix = "GNU Make "
        if line.hasPrefix(prefix) {
          let stripped = String(line.dropFirst(prefix.count))
          if !stripped.isEmpty { return stripped }
        }
        return line
      }
      return SystemToolStatus(name: "GNU Make", path: path, version: version, available: true)
    }
    return SystemToolStatus(
      name: "GNU Make",
      path: path,
      version: nil,
      available: false,
      detail: TekmorLocalization.core(
        .init(
          "core.cube.makeUnavailable",
          defaultValue: "System Make is unavailable. Unix Makefiles builds require Make.",
          bundle: .atURL(Bundle.module.bundleURL)))
    )
  }

  /// Reports the active tools, verified fallback versions, and versions eligible for cleanup.
  public func toolStatus() async throws -> CubeToolStatus {
    try await toolStatus(includeVersionHistory: true)
  }

  private func toolStatus(includeVersionHistory: Bool) async throws -> CubeToolStatus {
    let installed = try await installedBundles()
    var active: [String: CubeBundle] = [:]
    var issues: [String: String] = [:]
    var previous: [CubeBundle] = []
    var obsolete: [CubeBundle] = []
    for name in Self.managedBundleNames {
      let versions = installed.filter { $0.name == name }.sorted(by: Self.newerBundle)
      guard let bundle = versions.first else { continue }
      active[name] = bundle
      let older = versions.filter { Self.isNewerVersion(bundle.version, than: $0.version) }
      let checkHistory = includeVersionHistory && !older.isEmpty
      let issue = try await bundleIssue(
        bundle, checkOwnership: !older.isEmpty, launch: checkHistory)
      issues[name] = issue
      if checkHistory {
        var fallback: CubeBundle?
        for candidate in older {
          if try await candidateRegistry(candidate).bundleIssue(
            candidate, checkOwnership: true, launch: true) == nil
          {
            fallback = candidate
            if older.first?.id == candidate.id { previous.append(candidate) }
            break
          }
        }
        if issue == nil || fallback != nil {
          obsolete += older.filter { $0.version != fallback?.version }
        }
      }
    }
    let build = Self.defaultBuildBundles.map { active[$0.name] ?? $0 }
    let missing = build.filter { !$0.installed }.map(\.name)
    let hasProgrammer = active[Self.programmerBundleName] != nil
    let systemMake = try await Self.detectSystemMake(environment: processEnvironment)
    return CubeToolStatus(
      buildBundles: build,
      programmerBundles: active[Self.programmerBundleName].map { [$0] }
        ?? Self.defaultProgrammerBundles,
      previousBundles: previous, obsoleteBundles: obsolete,
      buildIssue: missing.isEmpty
        ? build.compactMap { issues[$0.name] }.first
        : missingBuildBundlesMessage(missing),
      programmerIssue: hasProgrammer
        ? issues[Self.programmerBundleName]
        : missingBundleMessage(for: Self.programmerBundleName),
      systemMake: systemMake)
  }

  /// Returns whether `lhs` is strictly newer than `rhs` using numeric version ordering.
  public static func isNewerVersion(_ lhs: String, than rhs: String) -> Bool {
    lhs.compare(rhs, options: .numeric) == .orderedDescending
  }

  /// Extracts the leading integer major version component from a bundle version string.
  public static func majorVersion(of version: String) -> Int? {
    let prefix = version.prefix(while: \.isNumber)
    return prefix.isEmpty ? nil : Int(prefix)
  }

  /// Queries ST's online bundle repository for the latest managed components compatible with this Mac.
  public func latestOnlineBundles() async throws -> [String: CubeOnlineBundle] {
    let result = try await run(["--json", "bundle", "list-online"], timeout: .seconds(30))
    try result.requireSuccess(
      TekmorLocalization.core(
        .init(
          "core.cube.opListOnlineBundles", defaultValue: "Checking for component updates",
          bundle: .atURL(Bundle.module.bundleURL))))
    let entries = try JSONDecoder().decode([OnlineBundle].self, from: Data(result.output.utf8))
    let supported = Set(Self.managedBundleNames)
    var latest: [String: CubeOnlineBundle] = [:]
    for entry in entries {
      let name = entry.details.name
      let version = entry.details.version
      let platform = entry.details.platform
      guard !name.isEmpty, !version.isEmpty else {
        throw TekmorError(
          TekmorLocalization.core(
            .init(
              "core.cube.invalidOnlineBundleInfo",
              defaultValue: "CubeCLI returned invalid online component information.",
              bundle: .atURL(Bundle.module.bundleURL))))
      }
      guard supported.contains(name), Self.supportsPlatform(platform) else { continue }
      let candidate = CubeOnlineBundle(
        name: name, version: version, platform: platform, packedSize: entry.packedSize)
      if let existing = latest[name] {
        if Self.isNewerVersion(candidate.version, than: existing.version)
          || (candidate.version == existing.version && candidate.platform == Self.hostPlatform
            && existing.platform != Self.hostPlatform)
        {
          latest[name] = candidate
        }
      } else {
        latest[name] = candidate
      }
    }
    return latest
  }

  public func installBundle(_ name: String, log: @escaping ToolLog = { _ in }) async throws {
    try requireSupportedBundle(name)
    let result = try await run(["bundle", "install", name, "--yes"], log: log)
    try result.requireSuccess(
      TekmorLocalization.core(
        .init(
          "core.cube.opInstallBundle", defaultValue: "Installing component \(name)",
          bundle: .atURL(Bundle.module.bundleURL))))
    guard let bundle = try await newestInstalledBundle(named: name) else {
      throw TekmorError(missingBundleMessage(for: name))
    }
    if let issue = try await bundleIssue(bundle, checkOwnership: false, launch: false) {
      throw TekmorError(issue)
    }
  }

  public func prepareBuildTools(log: @escaping ToolLog = { _ in }) async throws {
    let installedNames = Set(try await installedBundles().map(\.name))
    let missing = Self.defaultBuildNames.filter { !installedNames.contains($0) }
    let targets = missing.isEmpty ? Self.defaultBuildNames : missing
    let result = try await run(["bundle", "install", "--yes"] + targets, log: log)
    try result.requireSuccess(
      TekmorLocalization.core(
        .init(
          "core.cube.opPrepareBuild", defaultValue: "Preparing build components",
          bundle: .atURL(Bundle.module.bundleURL))))
    _ = try await buildRuntime()
  }

  public func prepareProgrammer(log: @escaping ToolLog = { _ in }) async throws {
    try await installBundle(Self.programmerBundleName, log: log)
  }

  public func prepareAllTools(log: @escaping ToolLog = { _ in }) async throws {
    let installedNames = Set(try await installedBundles().map(\.name))
    let allRequired = Self.managedBundleNames
    let missing = allRequired.filter { !installedNames.contains($0) }
    let targets = missing.isEmpty ? allRequired : missing
    let result = try await run(["bundle", "install", "--yes"] + targets, log: log)
    try result.requireSuccess(
      TekmorLocalization.core(
        .init(
          "core.cube.opPrepareAll", defaultValue: "Preparing required components",
          bundle: .atURL(Bundle.module.bundleURL))))
    let status = try await toolStatus(includeVersionHistory: false)
    if let issue = status.buildIssue ?? status.programmerIssue { throw TekmorError(issue) }
    _ = try buildRuntime(using: status.buildBundles)
  }

  /// Stages and verifies the exact newer version before making it available in the local registry.
  /// Keeps installed versions available for rollback.
  public func updateBundle(
    _ name: String, targetVersion: String, log: @escaping ToolLog = { _ in }
  ) async throws {
    try requireSupportedBundle(name)
    guard let registryPath = processEnvironment["CUBE_BUNDLE_PATH"], registryPath.hasPrefix("/")
    else { throw invalidBundleInfo() }
    guard Self.isBundlePathComponent(targetVersion),
      let current = try await newestInstalledBundle(named: name),
      Self.isNewerVersion(targetVersion, than: current.version)
    else {
      throw changedBundleVersion()
    }
    let registry = URL(filePath: registryPath, directoryHint: .isDirectory)
      .resolvingSymlinksInPath()
    // CubeCLI skips dot-prefixed registry roots when recursively listing installed versions.
    let stage = registry.deletingLastPathComponent().appendingPathComponent(
      "bundle-update-\(UUID())", isDirectory: true)
    let files = FileManager.default
    try files.createDirectory(at: stage, withIntermediateDirectories: false)
    do {
      let staged = isolatedRegistry(stage)
      let result = try await staged.run(
        ["bundle", "install", "--yes", "\(name)@\(targetVersion)"],
        timeout: .seconds(1_800), log: log)
      try result.requireSuccess(
        TekmorLocalization.core(
          .init(
            "core.cube.opUpdateBundle", defaultValue: "Updating component \(name)",
            bundle: .atURL(Bundle.module.bundleURL))))

      let downloaded = try await staged.installedBundles()
      guard
        let candidate = downloaded.first(where: {
          $0.name == name && $0.version == targetVersion
        })
      else { throw changedBundleVersion() }
      let candidatePath = try stagedBundlePath(candidate, in: stage)
      if let issue = try await staged.bundleIssue(candidate, checkOwnership: true, launch: true) {
        throw TekmorError(issue)
      }

      let latestInstalled = try await installedBundles()
      guard
        latestInstalled.filter({ $0.name == name }).sorted(by: Self.newerBundle).first?.id
          == current.id
      else { throw changedBundleVersion() }
      let localIDs = Set(latestInstalled.map(\.id))
      let dependencies = downloaded.filter { $0.id != candidate.id && !localIDs.contains($0.id) }
      if let dependency = dependencies.first(where: { Self.managedBundleNames.contains($0.name) }) {
        throw TekmorError(
          TekmorLocalization.core(
            .init(
              "core.cube.confirmDependencyUpdate",
              defaultValue:
                "Update \(dependency.name) to \(dependency.version) before updating \(name).",
              bundle: .atURL(Bundle.module.bundleURL))))
      }
      // Publish dependencies first. Moving the verified candidate last commits the update.
      // A canceled or unsuccessful install cannot expose a partial candidate to the live CLI.
      for dependency in dependencies {
        let dependencyPath = try stagedBundlePath(dependency, in: stage)
        try Task.checkCancellation()
        try publishBundle(at: dependencyPath, from: stage, to: registry)
      }
      try Task.checkCancellation()
      try publishBundle(at: candidatePath, from: stage, to: registry)
    } catch {
      do {
        try files.removeItem(at: stage)
      } catch let cleanupError {
        log("\(cleanupError.localizedDescription)\n")
      }
      throw error
    }
    try files.removeItem(at: stage)
  }

  /// Restores a verified local version by removing the installed replacement.
  public func restorePreviousBundle(
    _ previous: CubeBundle, replacing current: CubeBundle, log: @escaping ToolLog = { _ in }
  ) async throws {
    try requireSupportedBundle(current.name)
    guard previous.name == current.name,
      Self.isNewerVersion(current.version, than: previous.version)
    else { throw changedBundleVersion() }
    let installed = try await installedBundles().filter { $0.name == current.name }.sorted(
      by: Self.newerBundle)
    guard installed.first?.id == current.id,
      let replacement = installed.first(where: { $0.id == previous.id })
    else { throw changedBundleVersion() }
    if installed.first(where: { $0.version != current.version })?.id != previous.id {
      throw TekmorError(
        TekmorLocalization.core(
          .init(
            "core.cube.interveningBundleVersions",
            defaultValue:
              "Remove the other versions newer than \(previous.version) before restoring it.",
            bundle: .atURL(Bundle.module.bundleURL))))
    }
    if let issue = try await candidateRegistry(replacement).bundleIssue(
      replacement, checkOwnership: true, launch: true)
    {
      throw TekmorError(issue)
    }
    guard
      try await installedBundles().filter({ $0.name == current.name }).sorted(
        by: Self.newerBundle) == installed
    else { throw changedBundleVersion() }
    try await removeBundleVersions([current], log: log)
  }

  /// Removes requested versions that are still obsolete, preserving the active tool and its fallback.
  public func removeObsoleteBundles(
    _ bundles: [CubeBundle], log: @escaping ToolLog = { _ in }
  ) async throws {
    guard !bundles.isEmpty else { return }
    let requested = Set(bundles.map(\.id))
    let targets = try await toolStatus().obsoleteBundles.filter { requested.contains($0.id) }
    try await removeBundleVersions(targets, log: log)
  }

  /// Environment additions for an interactive shell using installed Tekmor tools.
  public func terminalEnvironment(inheriting environment: [String: String]) async throws -> [String:
    String]
  {
    let installed = try await installedBundles()
    let names = Set(installed.map(\.name))
    async let cmake = names.contains("cmake") ? resolvedExecutable("cmake") : nil
    async let ninja = names.contains("ninja") ? resolvedExecutable("ninja") : nil
    let gcc = installed.filter { $0.name == "gnu-tools-for-stm32" }.sorted(by: Self.newerBundle)
      .first?.path?.appendingPathComponent("bin/arm-none-eabi-gcc")
    let tools = try await [executable, cmake, ninja, gcc].compactMap { $0 }
    var paths = tools.filter { FileManager.default.isExecutableFile(atPath: $0.path) }
      .map { $0.deletingLastPathComponent().path }
      .filter { !$0.contains(":") }
    let inherited = environment["PATH"] ?? "/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin"
    paths += inherited.split(separator: ":").map(String.init)
    var seen: Set<String> = []
    var additions = ["PATH": paths.filter { seen.insert($0).inserted }.joined(separator: ":")]
    for key in ["CUBE_BUNDLE_PATH", "CUBE_CACHE_PATH", "CUBE_LOG_PATH"] {
      additions[key] = processEnvironment[key]
    }
    return additions
  }

  private func resolvedExecutable(_ name: String) async throws -> URL? {
    let data = try await resolve(name)
    let command = try JSONDecoder().decode(ResolvedCommand.self, from: data).command
    guard let path = command.first, path.hasPrefix("/") else {
      throw TekmorError(unavailableCommandMessage(name))
    }
    return URL(filePath: path)
  }

  func buildRuntime() async throws -> CubeBuildRuntime {
    let status = try await toolStatus(includeVersionHistory: false)
    if let issue = status.buildIssue { throw TekmorError(issue) }
    return try buildRuntime(using: status.buildBundles)
  }

  private func buildRuntime(using bundles: [CubeBundle]) throws -> CubeBuildRuntime {
    let bins = bundles.compactMap { $0.path?.appendingPathComponent("bin").path }
    var additions = ["PATH": (bins + [processEnvironment["PATH"] ?? ""]).joined(separator: ":")]
    for bundle in bundles {
      guard let root = bundle.path else { continue }
      let data: Data
      do {
        data = try Data(contentsOf: root.appendingPathComponent("CubeBundle.json"))
      } catch let error as CocoaError where error.code == .fileReadNoSuchFile {
        continue
      }
      let definition = try JSONDecoder().decode(BundleExports.self, from: data)
      for name in definition.export ?? [] where name != "PATH" {
        if let value = definition.variables?[name]?.text {
          additions[name] = value.replacingOccurrences(of: "${CUBE_BUNDLE_ROOT}", with: root.path)
        }
      }
    }
    let root = bundles.first(where: { $0.name == "gnu-tools-for-stm32" })?.path
    let gcc = root?.appendingPathComponent("bin/arm-none-eabi-gcc")
    if let root, let gcc {
      additions["ARM_GNU_ROOT"] = root.path
      additions["ARM_GNU_GCC"] = gcc.path
      additions["CC"] = gcc.path
      additions["CXX"] = root.appendingPathComponent("bin/arm-none-eabi-g++").path
    }
    return CubeBuildRuntime(cli: settingEnvironment(additions), gcc: gcc, bundles: bundles)
  }

  private func newestInstalledBundle(named name: String) async throws -> CubeBundle? {
    try await installedBundles().filter { $0.name == name }.sorted(by: Self.newerBundle).first
  }

  private func isolatedRegistry(_ path: URL) -> Self {
    settingEnvironment(["CUBE_BUNDLE_PATH": path.path, "CUBE_BUNDLE_PATH_EXTRA": ""])
  }

  private func candidateRegistry(_ bundle: CubeBundle) throws -> Self {
    guard let path = bundle.path else { throw invalidBundleInfo() }
    // CubeCLI accepts a bundle's own root as a registry, including when a higher version is active.
    return isolatedRegistry(path)
  }

  private func stagedBundlePath(_ bundle: CubeBundle, in stage: URL) throws -> String {
    let relativePath = "\(bundle.name)/\(bundle.version)"
    let expected = stage.appendingPathComponent(relativePath, isDirectory: true)
    guard let path = bundle.path?.resolvingSymlinksInPath().path,
      path == expected.path
    else { throw invalidBundleInfo() }
    return relativePath
  }

  private func publishBundle(at relativePath: String, from stage: URL, to registry: URL) throws {
    let files = FileManager.default
    let destination = registry.appendingPathComponent(relativePath, isDirectory: true)
    let parent = destination.deletingLastPathComponent()
    try files.createDirectory(at: parent, withIntermediateDirectories: true)
    guard parent.resolvingSymlinksInPath().path == parent.path else { throw invalidBundleInfo() }
    let source = stage.appendingPathComponent(relativePath, isDirectory: true)
    // Publishing uses one rename and never overwrites a version another process already installed.
    guard renamex_np(source.path, destination.path, UInt32(RENAME_EXCL)) == 0 else {
      throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
    }
  }

  private func installedBundles() async throws -> [CubeBundle] {
    let result = try await run(["--json", "bundle", "list"], timeout: .seconds(15))
    try result.requireSuccess(
      TekmorLocalization.core(
        .init(
          "core.cube.opListBundles", defaultValue: "Listing installed components",
          bundle: .atURL(Bundle.module.bundleURL))))
    let entries = try JSONDecoder().decode([InstalledBundle].self, from: Data(result.output.utf8))
    return try entries.filter { Self.supportsPlatform($0.details.platform) }.map { entry in
      guard entry.path.hasPrefix("/"), Self.isBundlePathComponent(entry.details.name),
        Self.isBundlePathComponent(entry.details.version)
      else { throw invalidBundleInfo() }
      return CubeBundle(
        name: entry.details.name, version: entry.details.version, platform: entry.details.platform,
        path: URL(filePath: entry.path, directoryHint: .isDirectory), installed: true)
    }
  }

  private func bundleIssue(
    _ bundle: CubeBundle, checkOwnership: Bool, launch: Bool
  ) async throws -> String? {
    do {
      guard let root = bundle.path?.resolvingSymlinksInPath() else { throw invalidBundleInfo() }
      if bundle.name == "gnu-tools-for-stm32" {
        for name in ["arm-none-eabi-gcc", "arm-none-eabi-g++"] {
          let path = root.appendingPathComponent("bin/" + name)
          guard try usableExecutable(path, inside: root) else {
            return TekmorLocalization.core(
              .init(
                "core.cube.compilerUnavailable",
                defaultValue:
                  "ARM GCC toolchain is unavailable. Reinstall build components in Toolchains.",
                bundle: .atURL(Bundle.module.bundleURL)))
          }
          if launch {
            try await probeStartup(
              path, arguments: [], environment: processEnvironment)
          }
        }
        return nil
      }
      let data = try await resolve(bundle.name)
      let resolved = try JSONDecoder().decode(ResolvedCommand.self, from: data)
      guard let path = resolved.command.first, path.hasPrefix("/"),
        !checkOwnership
          || (resolved.bundle?.name == bundle.name && resolved.bundle?.version == bundle.version),
        try usableExecutable(URL(filePath: path), inside: checkOwnership ? root : nil)
      else {
        return unavailableCommandMessage(bundle.name)
      }
      if launch {
        let environment = processEnvironment.merging(resolved.exported ?? [:]) { _, value in value }
        try await probeStartup(
          URL(filePath: path), arguments: Array(resolved.command.dropFirst()),
          environment: environment)
      }
      return nil
    } catch let error as TekmorError {
      return error.localizedDescription
    } catch let error as CommandTimeout {
      return error.localizedDescription
    } catch let error as POSIXError
      where [.ENOEXEC, .EBADARCH, .EBADEXEC, .ENOENT, .EACCES].contains(error.code)
    {
      return "\(unavailableCommandMessage(bundle.name))\n\(error.localizedDescription)"
    }
  }

  private func usableExecutable(_ path: URL, inside root: URL?) throws -> Bool {
    guard FileManager.default.isExecutableFile(atPath: path.path) else { return false }
    let resolved = path.resolvingSymlinksInPath()
    if let root, !resolved.path.hasPrefix(root.path + "/") { return false }
    return try resolved.resourceValues(forKeys: [.isRegularFileKey]).isRegularFile == true
  }

  private func probeStartup(
    _ path: URL, arguments: [String], environment: [String: String]
  ) async throws {
    let result = try await CommandRunner().run(
      path, arguments + ["--version"], environment: environment, timeout: .seconds(10))
    try result.requireSuccess(
      TekmorLocalization.core(
        .init(
          "core.cube.opVerifyBundleExecutable", defaultValue: "Starting \(path.lastPathComponent)",
          bundle: .atURL(Bundle.module.bundleURL))))
  }

  private func unavailableCommandMessage(_ command: String) -> String {
    TekmorLocalization.core(
      .init(
        "core.cube.commandUnavailable",
        defaultValue:
          "CubeCLI command \(command) is unavailable. Install its component in Toolchains.",
        bundle: .atURL(Bundle.module.bundleURL)))
  }

  private func requireSupportedBundle(_ name: String) throws {
    let supported = Set(Self.managedBundleNames)
    guard supported.contains(name) else {
      throw TekmorError(
        TekmorLocalization.core(
          .init(
            "core.cube.unsupportedBundle",
            defaultValue: "Unsupported CubeCLI component “\(name)”.",
            bundle: .atURL(Bundle.module.bundleURL))))
    }
  }

  private func missingBundleMessage(for name: String) -> String {
    if name == Self.programmerBundleName {
      return TekmorLocalization.core(
        .init(
          "core.cube.missingProgrammerBundle",
          defaultValue: "Install STM32CubeProgrammer in Toolchains.",
          bundle: .atURL(Bundle.module.bundleURL)))
    }
    return missingBuildBundlesMessage([name])
  }

  private func missingBuildBundlesMessage(_ names: [String]) -> String {
    TekmorLocalization.core(
      .init(
        "core.cube.missingBuildBundles",
        defaultValue:
          "Install the missing build components in Toolchains: \(names.joined(separator: ", ")).",
        bundle: .atURL(Bundle.module.bundleURL)))
  }

  private func changedBundleVersion() -> TekmorError {
    TekmorError(
      TekmorLocalization.core(
        .init(
          "core.cube.bundleVersionChanged",
          defaultValue: "Installed component versions changed. Refresh Toolchains and try again.",
          bundle: .atURL(Bundle.module.bundleURL))))
  }

  private func invalidBundleInfo() -> TekmorError {
    TekmorError(
      TekmorLocalization.core(
        .init(
          "core.cube.invalidBundleInfo",
          defaultValue: "CubeCLI returned invalid component information.",
          bundle: .atURL(Bundle.module.bundleURL))))
  }

  private func removeBundleVersions(
    _ bundles: [CubeBundle], log: @escaping ToolLog
  ) async throws {
    var seen: Set<String> = []
    let identifiers = bundles.compactMap { bundle -> String? in
      let identifier = "\(bundle.name)@\(bundle.version)"
      return seen.insert(identifier).inserted ? identifier : nil
    }
    guard !identifiers.isEmpty else { return }
    log(
      TekmorLocalization.core(
        .init(
          "core.cube.removingBundleVersionsLog",
          defaultValue: "Removing component versions: \(identifiers.joined(separator: ", "))",
          bundle: .atURL(Bundle.module.bundleURL))) + "\n")
    let result = try await run(
      ["bundle", "remove", "--yes"] + identifiers, timeout: .seconds(60), log: log)
    try result.requireSuccess(
      TekmorLocalization.core(
        .init(
          "core.cube.opRemoveBundles", defaultValue: "Removing component versions",
          bundle: .atURL(Bundle.module.bundleURL))))
  }

  private static var hostPlatform: String { "aarch64-darwin" }
  private static func supportsPlatform(_ platform: String) -> Bool {
    [hostPlatform, "darwin", "all"].contains(platform)
  }

  private static func isBundlePathComponent(_ component: String) -> Bool {
    !component.isEmpty && component != "." && component != ".."
      && component.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber || ".+-_".contains($0)) }
  }

  private static func newerBundle(_ left: CubeBundle, _ right: CubeBundle) -> Bool {
    if left.version == right.version {
      return left.platform == hostPlatform && right.platform != hostPlatform
    }
    return isNewerVersion(left.version, than: right.version)
  }

  private struct InstalledBundle: Decodable {
    struct Details: Decodable {
      let name: String
      let version: String
      let platform: String
    }
    let path: String
    let details: Details
  }
  private struct OnlineBundle: Decodable {
    let packedSize: Int64?
    let details: InstalledBundle.Details

    enum CodingKeys: String, CodingKey {
      case packedSize = "packed_size"
      case details
    }
  }
  private struct ResolvedCommand: Decodable {
    struct Owner: Decodable {
      let name: String
      let version: String
    }

    let command: [String]
    let bundle: Owner?
    let exported: [String: String]?
  }
  private struct BundleExports: Decodable {
    struct Variable: Decodable {
      private enum PathChange: String, CodingKey { case prepend, append }

      let text: String?

      init(from decoder: any Decoder) throws {
        let value = try decoder.singleValueContainer()
        do {
          text = try value.decode(String.self)
        } catch DecodingError.typeMismatch {
          let paths = try decoder.container(keyedBy: PathChange.self)
          _ = try paths.decodeIfPresent([String].self, forKey: .prepend)
          _ = try paths.decodeIfPresent([String].self, forKey: .append)
          text = nil
        }
      }
    }
    let variables: [String: Variable]?
    let export: [String]?
  }
}
