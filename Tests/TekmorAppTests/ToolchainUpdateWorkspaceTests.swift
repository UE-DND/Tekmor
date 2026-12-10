import Foundation
import TekmorCore
import Testing

@testable import Tekmor

@MainActor
struct ToolchainUpdateWorkspaceTests {
  @Test func compilerConfirmationUsesDisplayedVersionAndAllowsRestore() async throws {
    let fixture = try Fixture()
    defer { fixture.remove() }
    let workspace = fixture.workspace
    await workspace.refreshTools()
    let gcc = try #require(workspace.updatableTargets.first { $0.name == "gnu-tools-for-stm32" })

    workspace.requestToolUpdates([gcc])
    let confirmation = try #require(workspace.pendingToolConfirmation)
    #expect(confirmation == .compilerUpdate([gcc], current: Fixture.oldGCC, next: Fixture.newGCC))
    #expect(!workspace.canStartAction)

    try fixture.publishCatalog(gccVersion: "16.1.0")
    await workspace.checkToolUpdates()
    #expect(workspace.updatableTargets.first { $0.name == gcc.name }?.version == "16.1.0")
    workspace.confirmPendingToolAction()
    try await waitUntil { !workspace.running }

    let updated = try #require(workspace.buildBundleRows.first { $0.name == gcc.name })
    let previous = try #require(workspace.previousBundles.first { $0.name == gcc.name })
    #expect(updated.version == Fixture.newGCC)
    #expect(previous.version == Fixture.oldGCC)
    #expect(workspace.buildToolsIssue == nil)
    #expect(workspace.obsoleteBundles.isEmpty)

    workspace.requestRestoreBundle(previous, replacing: updated)
    #expect(workspace.pendingToolConfirmation == .restore(previous, replacing: updated))
    #expect(!workspace.canStartAction)
    workspace.confirmPendingToolAction()
    try await waitUntil { !workspace.running }

    #expect(workspace.buildBundleRows.first { $0.name == gcc.name }?.version == Fixture.oldGCC)
    #expect(
      workspace.statusState == .toolRestored(workspace.toolName(gcc.name), version: Fixture.oldGCC))
    #expect(workspace.previousBundles.allSatisfy { $0.name != gcc.name })
    #expect(workspace.buildToolsIssue == nil)
  }

  @Test func cancellingBatchKeepsToolActionsGatedUntilInstalledVersionsAreRefreshed() async throws {
    let fixture = try Fixture()
    defer { fixture.remove() }
    let workspace = fixture.workspace
    await workspace.refreshTools()
    let targets = workspace.updatableTargets
    #expect(targets.map(\.name) == ["cmake", "gnu-tools-for-stm32"])
    try fixture.signal("pause-compiler-install")

    workspace.requestToolUpdates(targets)
    let confirmation = try #require(workspace.pendingToolConfirmation)
    #expect(confirmation == .compilerUpdate(targets, current: Fixture.oldGCC, next: Fixture.newGCC))
    workspace.confirmPendingToolAction()
    try await waitUntil { fixture.hasSignal("compiler-install-started") }

    try fixture.signal("pause-local-scan")
    workspace.cancel()
    try await waitUntil { fixture.hasSignal("local-scan-started") }
    #expect(workspace.running)
    #expect(!workspace.canStartAction)
    #expect(!workspace.canCancelTask)
    try fixture.clearSignal("pause-local-scan")
    try await waitUntil { !workspace.running }

    #expect(workspace.statusState == .cancelled)
    #expect(workspace.buildBundleRows.first { $0.name == "cmake" }?.version == Fixture.newCMake)
    #expect(
      workspace.buildBundleRows.first { $0.name == "gnu-tools-for-stm32" }?.version
        == Fixture.oldGCC)
    #expect(workspace.updatableTargets.map(\.name) == ["gnu-tools-for-stm32"])
    #expect(workspace.buildToolsIssue == nil)
    #expect(workspace.programmerIssue == nil)
  }

  @Test func concurrentCatalogRequestsShareTheResultAndKeepItAfterARefreshFailure() async throws {
    let fixture = try Fixture()
    defer { fixture.remove() }
    let workspace = fixture.workspace
    try fixture.signal("pause-catalog")

    let refresh = Task { await workspace.refreshTools() }
    try await waitUntil { fixture.hasSignal("catalog-started") }
    #expect(workspace.checkingToolUpdates)
    var joined = false
    let check = Task {
      joined = true
      await workspace.checkToolUpdates()
      #expect(workspace.updatableTargets.map(\.version) == [Fixture.newCMake, Fixture.newGCC])
    }
    try await waitUntil { joined }
    try fixture.clearSignal("pause-catalog")
    await refresh.value
    await check.value

    #expect(workspace.updatableTargets.map(\.version) == [Fixture.newCMake, Fixture.newGCC])
    #expect(workspace.toolUpdateCheckError == nil)
    #expect(!workspace.checkingToolUpdates)

    try fixture.signal("fail-catalog")
    await workspace.checkToolUpdates()
    #expect(workspace.toolUpdateCheckError?.contains("Catalog temporarily unavailable") == true)
    #expect(workspace.updatableTargets.map(\.version) == [Fixture.newCMake, Fixture.newGCC])
  }

  @Test func batchUpdatesYieldToRepairWhenAnInstalledToolFailsValidation() async throws {
    let fixture = try Fixture()
    defer { fixture.remove() }
    let workspace = fixture.workspace
    await workspace.refreshTools()
    #expect(workspace.updatableTargets.map(\.name) == ["cmake", "gnu-tools-for-stm32"])

    let cmake = try #require(workspace.buildBundleRows.first { $0.name == "cmake" })
    let directory = try #require(cmake.path)
    try FileManager.default.removeItem(at: directory.appending(path: "bin/cmake"))
    await workspace.refreshTools()

    #expect(workspace.missingRequiredToolCount == 0)
    #expect(workspace.toolchainValidationIssue?.contains("cmake") == true)
    #expect(workspace.updatableTargets.isEmpty)
    #expect(workspace.availableUpdate(for: cmake)?.version == Fixture.newCMake)
  }

  @Test func configureFailureLinksToHiddenOutputAndClearsOnProjectClose() async throws {
    let fixture = try Fixture()
    defer { fixture.remove() }
    let workspace = fixture.workspace
    await workspace.refreshTools()
    let project = try fixture.makeProject()
    try Data(#"{"version":3,"configurePresets":[{"name":"Debug","generator":"Ninja"}]}"#.utf8)
      .write(to: project.appending(path: "CMakePresets.json"))
    try #require(workspace.acceptDrop([project]))
    try await waitUntil { !workspace.discoveringTargets }
    let message = try #require(workspace.errorMessage)
    #expect(workspace.output.log.contains(message))

    workspace.showSerialMonitor()
    #expect(workspace.errorLogToReveal == .build)
    workspace.toggleSplitConsole()
    #expect(workspace.workbench.root.visiblePanes == [.buildLog, .serial])
    #expect(workspace.errorLogToReveal == nil)
    workspace.selectSidebarItem(.devices)
    #expect(workspace.errorLogToReveal == .build)
    workspace.showBuildLog()
    workspace.start(.inspect)
    try await waitUntil { !workspace.running }
    #expect(workspace.statusState == .failed)
    workspace.closeProject()
    #expect(workspace.statusState == .ready)
    #expect(workspace.output.log.isEmpty)
    #expect(workspace.errorMessage == nil)
  }

  @Test func toolUpdateFailureKeepsItsLogWhenOpeningAndClosingAProject() async throws {
    let fixture = try Fixture()
    defer { fixture.remove() }
    let workspace = fixture.workspace
    await workspace.refreshTools()
    let update = try #require(workspace.updatableTargets.first { $0.name == "cmake" })
    try FileManager.default.removeItem(
      at: fixture.directory.appending(path: "available/cmake/\(update.version)"))
    workspace.requestToolUpdates([update])
    try await waitUntil { !workspace.running }
    let message = try #require(workspace.errorMessage)
    let log = workspace.output.toolLog
    #expect(log.contains(message))

    try #require(workspace.acceptDrop([try fixture.makeProject()]))
    #expect(workspace.errorMessage == message)
    #expect(workspace.errorLogToReveal == .tools)
    workspace.closeProject()
    #expect(workspace.statusState == .failed)
    #expect(workspace.errorMessage == message)
    #expect(workspace.errorLogToReveal == .tools)
    #expect(workspace.output.toolLog == log)
  }

  private func waitUntil(_ condition: () -> Bool, sourceLocation: SourceLocation = #_sourceLocation)
    async throws
  {
    let deadline = ContinuousClock.now + .seconds(5)
    while !condition(), ContinuousClock.now < deadline {
      try await Task.sleep(for: .milliseconds(20))
    }
    try #require(condition(), sourceLocation: sourceLocation)
  }

  @MainActor private struct Fixture {
    static let oldGCC = "14.3.1+st.2"
    static let newGCC = "15.3.1+st.1"
    static let oldCMake = "4.4.0+st.1"
    static let newCMake = "4.4.1+st.1"

    let directory: URL
    let suiteName = "app.tekmor.tests.\(UUID().uuidString)"
    let defaults: UserDefaults
    let workspace: Workspace

    init() throws {
      try #require(Workspace.isHostingAppTests)
      directory = FileManager.default.temporaryDirectory.resolvingSymlinksInPath()
        .appendingPathComponent("tekmor-tools-\(UUID().uuidString)", isDirectory: true)
      defaults = try #require(UserDefaults(suiteName: suiteName))
      defaults.set(directory.path, forKey: "toolDirectory")
      workspace = Workspace(
        preferences: defaults, discoverSerial: { [] }, discoverProbes: { [] }, discoverDFU: { [] })

      let executable = CubeInstallation(directory: directory).executable
      let bin = executable.deletingLastPathComponent()
      try FileManager.default.createDirectory(at: bin, withIntermediateDirectories: true)
      try Data(CubeInstallation.sha256.utf8).write(
        to: bin.deletingLastPathComponent().appendingPathComponent(".tekmor.sha256"))
      try writeExecutable(executable, script: Self.cubeScript)

      try writeBundle("cmake", version: Self.oldCMake, executableNames: ["cmake"])
      try writeBundle("ninja", version: "1.13.2+st.1", executableNames: ["ninja"])
      try writeBundle("programmer", version: "2.23.0", executableNames: ["STM32_Programmer_CLI"])
      try writeBundle(
        "gnu-tools-for-stm32", version: Self.oldGCC,
        executableNames: ["arm-none-eabi-gcc", "arm-none-eabi-g++"])
      try writeBundle(
        "cmake", version: Self.newCMake, executableNames: ["cmake"], in: "available")
      try writeBundle(
        "gnu-tools-for-stm32", version: Self.newGCC,
        executableNames: ["arm-none-eabi-gcc", "arm-none-eabi-g++"], in: "available")
      try publishCatalog(gccVersion: Self.newGCC)
    }

    func makeProject() throws -> URL {
      let project = directory.appending(path: "Board", directoryHint: .isDirectory)
      try FileManager.default.createDirectory(at: project, withIntermediateDirectories: false)
      try Data("project(Board C)\n".utf8).write(to: project.appending(path: "CMakeLists.txt"))
      return project
    }

    func publishCatalog(gccVersion: String) throws {
      let details = [
        ["name": "cmake", "version": Self.newCMake, "platform": "aarch64-darwin"],
        ["name": "gnu-tools-for-stm32", "version": gccVersion, "platform": "aarch64-darwin"],
      ]
      let entries = details.map { ["details": $0] }
      try JSONSerialization.data(withJSONObject: entries).write(
        to: directory.appendingPathComponent("online-bundles.json"), options: .atomic)
    }

    func signal(_ name: String) throws {
      try Data().write(to: directory.appendingPathComponent(name))
    }

    func clearSignal(_ name: String) throws {
      try FileManager.default.removeItem(at: directory.appendingPathComponent(name))
    }

    func hasSignal(_ name: String) -> Bool {
      FileManager.default.fileExists(atPath: directory.appendingPathComponent(name).path)
    }

    func remove() {
      defaults.removePersistentDomain(forName: suiteName)
      try? FileManager.default.removeItem(at: directory)
    }

    private func writeBundle(
      _ name: String, version: String, executableNames: [String], in registry: String = "bundles"
    ) throws {
      let root = directory.appendingPathComponent("\(registry)/\(name)/\(version)")
      let bin = root.appendingPathComponent("bin")
      try FileManager.default.createDirectory(at: bin, withIntermediateDirectories: true)
      try Data().write(to: root.appendingPathComponent("installed"))
      for name in executableNames {
        try writeExecutable(bin.appendingPathComponent(name), script: "printf '%s\\n' '\(version)'")
      }
    }

    private func writeExecutable(_ url: URL, script: String) throws {
      try Data("#!/bin/sh\n\(script)\n".utf8).write(to: url)
      try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: url.path)
    }

    private static let cubeScript = #"""
      set -eu
      root="$PWD"
      registry="$CUBE_BUNDLE_PATH"
      case "$*" in
        '--version')
          if [ -f "$root/pause-local-scan" ]; then
            : > "$root/local-scan-started"
            while [ -f "$root/pause-local-scan" ]; do /bin/sleep 0.02; done
          fi
          printf 'Mock CubeCLI\n' ;;
        '--json bundle list')
          printf '['
          separator=''
          for path in "$registry"/*/*; do
            [ -f "$path/installed" ] || continue
            version="${path##*/}"
            parent="${path%/*}"
            name="${parent##*/}"
            printf '%s{"path":"%s","details":{"name":"%s","version":"%s","platform":"aarch64-darwin"}}' "$separator" "$path" "$name" "$version"
            separator=','
          done
          printf ']\n' ;;
        '--json bundle list-online')
          /bin/mkdir "$root/catalog-active" || exit 3
          trap '/bin/rmdir "$root/catalog-active"' EXIT
          : > "$root/catalog-started"
          while [ -f "$root/pause-catalog" ]; do /bin/sleep 0.02; done
          if [ -f "$root/fail-catalog" ]; then
            printf 'Catalog temporarily unavailable\n' >&2
            exit 2
          fi
          /bin/cat "$root/online-bundles.json" ;;
        '--json --resolve '*)
          name="$3"
          command="$name"
          if [ "$name" = 'programmer' ]; then command='STM32_Programmer_CLI'; fi
          path=''
          if [ -f "$registry/installed" ]; then
            path="$registry"
          else
            for candidate in "$registry/$name"/*; do
              if [ -f "$candidate/installed" ]; then path="$candidate"; fi
            done
          fi
          [ -n "$path" ] || exit 4
          version="${path##*/}"
          printf '{"command":["%s/bin/%s"],"bundle":{"name":"%s","version":"%s"}}\n' "$path" "$command" "$name" "$version" ;;
        'bundle install --yes '*)
          name="${4%@*}"
          version="${4#*@}"
          if [ "$name" = 'gnu-tools-for-stm32' ] && [ -f "$root/pause-compiler-install" ]; then
            : > "$root/compiler-install-started"
            exec /bin/sleep 30
          fi
          /bin/mkdir -p "$registry/$name"
          /bin/cp -R "$root/available/$name/$version" "$registry/$name/$version" ;;
        'bundle remove --yes '*)
          shift 3
          for target do
            name="${target%@*}"
            version="${target#*@}"
            /bin/rm -r "$registry/$name/$version"
          done ;;
        *) exit 4 ;;
      esac
      """#
  }
}
