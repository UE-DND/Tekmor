import Foundation
import Testing

@testable import TekmorCore

@MainActor
@Test func globalBundleSelectionIgnoresProjectLocksAndSupportsSingleInstall() async throws {
  #expect(CubeCLI.displayVersion(from: "cube wrapper version: 0.10.3") == "0.10.3")
  #expect(CubeCLI.displayVersion(from: "Mock CubeCLI") == "Mock CubeCLI")

  let fixture = try WorkflowFixture()
  defer { fixture.remove() }
  try addMockCompilerVersion(in: fixture.project, version: "2.0")
  let settings = fixture.project.appendingPathComponent(".settings")
  try FileManager.default.createDirectory(at: settings, withIntermediateDirectories: false)
  try Data("{}".utf8).write(to: settings.appendingPathComponent("bundles.store.json"))

  let status = try await fixture.cube.toolStatus()
  #expect(status.buildIssue == nil)
  #expect(status.buildBundles.count == 3)
  #expect(status.buildBundles.first { $0.name == "gnu-tools-for-stm32" }?.version == "2.0")
  let runtime = try await fixture.cube.buildRuntime()
  #expect(
    runtime.gcc?.path
      == fixture.project.appendingPathComponent("gcc-2.0/bin/arm-none-eabi-gcc").path)
  #expect(
    runtime.cli.processEnvironment["ARM_GNU_ROOT"]
      == fixture.project.appendingPathComponent("gcc-2.0").path)
  let paths = (runtime.cli.processEnvironment["PATH"] ?? "").split(separator: ":").map(String.init)
  let compilerPath = try #require(
    paths.firstIndex(of: fixture.project.appendingPathComponent("gcc-2.0/bin").path))
  let systemPath = try #require(paths.firstIndex(of: "/opt/homebrew/bin"))
  #expect(compilerPath < systemPath)
  #expect(status.programmerBundles.map(\.installed) == [false])

  let listing = fixture.project.appendingPathComponent("bundles.json")
  let withProgrammer = try addMockProgrammer(in: fixture.project, to: Data(contentsOf: listing))
  try withProgrammer.write(to: fixture.project.appendingPathComponent("prepared-bundles.json"))
  try await fixture.cube.installBundle("programmer")
  let afterProgrammer = try await fixture.cube.toolStatus()
  #expect(afterProgrammer.programmerIssue == nil)
  await #expect(throws: TekmorError.self) {
    try await fixture.cube.installBundle("unknown-bundle")
  }
  let commands = try fixture.commands()
  #expect(commands.contains("bundle install programmer --yes"))
  #expect(!commands.contains("--project"))
}

private func addMockProgrammer(in directory: URL, to listingData: Data) throws -> Data {
  let root = directory.appendingPathComponent("programmer")
  let bin = root.appendingPathComponent("bin")
  try FileManager.default.createDirectory(at: bin, withIntermediateDirectories: true)
  try writeExecutable(
    bin.appendingPathComponent("STM32_Programmer_CLI"), body: "printf 'Mock programmer 2.0\\n'")
  var bundles = try #require(JSONSerialization.jsonObject(with: listingData) as? [[String: Any]])
  bundles.append([
    "path": root.path,
    "details": ["name": "programmer", "version": "2.0", "platform": "aarch64-darwin"],
  ])
  return try JSONSerialization.data(withJSONObject: bundles)
}

@MainActor
@Test func manualBundlePreparationCanRetryAfterFailureAndInstallMissingTools() async throws {
  let fixture = try WorkflowFixture()
  defer { fixture.remove() }
  let listing = fixture.project.appendingPathComponent("bundles.json")
  let prepared = try Data(contentsOf: listing)
  try prepared.write(to: fixture.project.appendingPathComponent("prepared-bundles.json"))
  try Data("[]".utf8).write(to: listing)
  let before = try await fixture.cube.toolStatus()
  #expect(before.buildBundles.allSatisfy { !$0.installed })
  let failure = fixture.project.appendingPathComponent("fail-install")
  try Data().write(to: failure)
  await #expect(throws: TekmorError.self) {
    try await fixture.cube.prepareBuildTools()
  }
  #expect(try Data(contentsOf: listing) == Data("[]".utf8))
  try FileManager.default.removeItem(at: failure)
  try await fixture.cube.prepareBuildTools()
  let ready = try await fixture.cube.toolStatus()
  #expect(ready.buildIssue == nil)
  let entries = try #require(JSONSerialization.jsonObject(with: prepared) as? [[String: Any]])
  let missingNinja = entries.filter {
    ($0["details"] as? [String: Any])?["name"] as? String != "ninja"
  }
  try JSONSerialization.data(withJSONObject: missingNinja).write(to: listing)
  let after = try await fixture.cube.toolStatus()
  #expect(after.buildBundles.first { $0.name == "ninja" }?.installed == false)
  let allPrepared = try addMockProgrammer(in: fixture.project, to: prepared)
  try allPrepared.write(to: fixture.project.appendingPathComponent("prepared-bundles.json"))
  try await fixture.cube.prepareAllTools()
  let allReady = try await fixture.cube.toolStatus()
  #expect(allReady.buildIssue == nil)
  #expect(allReady.programmerIssue == nil)
  let commands = try fixture.commands()
  #expect(commands.contains("bundle install --yes cmake gnu-tools-for-stm32 ninja"))
  #expect(commands.contains("bundle install --yes ninja programmer"))
  #expect(!commands.contains("bundle remove"))
  #expect(!commands.contains("--project"))
}

@MainActor
@Test func latestOnlineBundlesFiltersSupportedManagedToolsAndFailsFast() async throws {
  let fixture = try WorkflowFixture()
  defer { fixture.remove() }

  let onlineEntries: [[String: Any]] = [
    [
      "packed_size": 1024,
      "unpacked_size": 4096,
      "details": [
        "name": "gnu-tools-for-stm32", "version": "15.3.1+st.1", "platform": "aarch64-darwin",
      ],
    ],
    [
      "packed_size": 900,
      "unpacked_size": 3000,
      "details": [
        "name": "gnu-tools-for-stm32", "version": "14.3.1+st.2", "platform": "aarch64-darwin",
      ],
    ],
    [
      "packed_size": 200,
      "unpacked_size": 500,
      "details": ["name": "cmake", "version": "4.4.3+st.1", "platform": "darwin"],
    ],
    [
      "packed_size": 300,
      "unpacked_size": 600,
      "details": ["name": "cmake", "version": "9.9.9", "platform": "x86_64-linux"],
    ],
    [
      "packed_size": 50,
      "unpacked_size": 100,
      "details": ["name": "cube-wrapper", "version": "0.12.0", "platform": "aarch64-darwin"],
    ],
  ]
  try JSONSerialization.data(withJSONObject: onlineEntries).write(
    to: fixture.project.appendingPathComponent("online-bundles.json"))

  let online = try await fixture.cube.latestOnlineBundles()
  #expect(Set(online.keys) == ["gnu-tools-for-stm32", "cmake"])
  #expect(online["gnu-tools-for-stm32"]?.version == "15.3.1+st.1")
  #expect(online["gnu-tools-for-stm32"]?.packedSize == 1024)
  #expect(online["cmake"]?.version == "4.4.3+st.1")
  #expect(CubeCLI.isNewerVersion("15.3.1+st.1", than: "14.3.1+st.2"))
  #expect(CubeCLI.isNewerVersion("2.24.0+st.1", than: "2.23.0"))
  #expect(CubeCLI.majorVersion(of: "15.3.1+st.1") == 15)

  let failFlag = fixture.project.appendingPathComponent("fail-list-online")
  try Data().write(to: failFlag)
  await #expect(throws: TekmorError.self) {
    _ = try await fixture.cube.latestOnlineBundles()
  }
}

@MainActor
@Test func updatePublishesOnlyTheConfirmedCompilerAfterBothDriversCanStart() async throws {
  let fixture = try WorkflowFixture()
  defer { fixture.remove() }
  let name = "gnu-tools-for-stm32"
  try fixture.addRelease(
    name, version: "15.3.1+st.1",
    executables: [
      "arm-none-eabi-gcc": "exit 0", "arm-none-eabi-g++": "exit 0",
    ])

  try await fixture.cube.updateBundle(name, targetVersion: "15.3.1+st.1")
  let updated = try await fixture.cube.toolStatus()
  #expect(updated.buildBundles.first { $0.name == name }?.version == "15.3.1+st.1")
  #expect(updated.previousBundles.map(\.id) == ["gnu-tools-for-stm32@1.0:aarch64-darwin"])
  #expect(updated.obsoleteBundles.isEmpty)

  try fixture.addRelease(
    name, version: "16.0.0",
    executables: [
      "arm-none-eabi-gcc": "exit 0", "arm-none-eabi-g++": "exit 1",
    ])
  await #expect(throws: TekmorError.self) {
    try await fixture.cube.updateBundle(name, targetVersion: "16.0.0")
  }
  #expect(try await fixture.cube.toolStatus() == updated)

  await #expect(throws: TekmorError.self) {
    try await fixture.cube.updateBundle(name, targetVersion: "1.0")
  }
  #expect(try await fixture.cube.toolStatus() == updated)
}

@MainActor
@Test func programmerResolutionFailureLeavesTheCurrentVersionUsable() async throws {
  let fixture = try WorkflowFixture()
  defer { fixture.remove() }
  let listing = fixture.project.appendingPathComponent("bundles.json")
  try addMockProgrammer(in: fixture.project, to: Data(contentsOf: listing)).write(to: listing)
  try fixture.addRelease(
    "programmer", version: "2.24.0+st.1", executables: ["STM32_Programmer_CLI": "exit 0"],
    brokenResolve: true)

  await #expect(throws: TekmorError.self) {
    try await fixture.cube.updateBundle("programmer", targetVersion: "2.24.0+st.1")
  }
  let after = try await fixture.cube.toolStatus()
  #expect(after.programmerBundles.first?.version == "2.0")
  #expect(after.programmerIssue == nil)
  #expect(after.previousBundles.isEmpty)
}

@MainActor
@Test func cancelledOrUnsuccessfulInstallationLeavesTheLiveRegistryIntact() async throws {
  let fixture = try WorkflowFixture()
  defer { fixture.remove() }
  let before = try await fixture.cube.toolStatus()
  try fixture.addRelease("ninja", version: "2.0", executables: ["ninja": "exit 0"])

  let fail = fixture.project.appendingPathComponent("fail-after-staging")
  try Data().write(to: fail)
  await #expect(throws: TekmorError.self) {
    try await fixture.cube.updateBundle("ninja", targetVersion: "2.0")
  }
  #expect(try await fixture.cube.toolStatus() == before)
  try FileManager.default.removeItem(at: fail)

  try Data().write(to: fixture.project.appendingPathComponent("pause-after-staging"))
  let started = fixture.project.appendingPathComponent("install-staged")
  let update = Task {
    try await fixture.cube.updateBundle("ninja", targetVersion: "2.0")
  }
  defer { update.cancel() }
  let deadline = ContinuousClock.now.advanced(by: .seconds(4))
  while !FileManager.default.fileExists(atPath: started.path) && .now < deadline {
    try await Task.sleep(for: .milliseconds(20))
  }
  try #require(FileManager.default.fileExists(atPath: started.path))
  #expect(try await fixture.cube.toolStatus() == before)
  update.cancel()
  await #expect(throws: CancellationError.self) {
    try await update.value
  }
  #expect(try await fixture.cube.toolStatus() == before)
  let leftovers = try FileManager.default.contentsOfDirectory(atPath: fixture.project.path)
  #expect(leftovers.allSatisfy { !$0.hasPrefix("bundle-update-") })
}

@MainActor
@Test func staleCleanupRequestPreservesTheVersionNowKeptForRollback() async throws {
  let fixture = try WorkflowFixture()
  defer { fixture.remove() }
  for version in ["2.0", "3.0"] {
    try fixture.addRelease("ninja", version: version, executables: ["ninja": "exit 0"])
    try await fixture.cube.updateBundle("ninja", targetVersion: version)
  }
  let before = try await fixture.cube.toolStatus()
  let active = try #require(before.buildBundles.first { $0.name == "ninja" })
  let previous = try #require(before.previousBundles.first)
  #expect(active.version == "3.0")
  #expect(previous.version == "2.0")
  #expect(before.obsoleteBundles.map(\.id) == ["ninja@1.0:aarch64-darwin"])

  try await fixture.cube.restorePreviousBundle(previous, replacing: active)
  let restored = try await fixture.cube.toolStatus()
  #expect(restored.buildBundles.first { $0.name == "ninja" }?.version == "2.0")
  #expect(restored.previousBundles.map(\.id) == ["ninja@1.0:aarch64-darwin"])
  #expect(restored.obsoleteBundles.isEmpty)

  try await fixture.cube.removeObsoleteBundles(before.obsoleteBundles)
  #expect(try await fixture.cube.toolStatus() == restored)
}

@MainActor
@Test func cleanupOnlyDeletesExtrasAndRollbackRechecksThePreviousExecutable() async throws {
  let fixture = try WorkflowFixture()
  defer { fixture.remove() }
  for version in ["2.0", "3.0"] {
    try fixture.addRelease("ninja", version: version, executables: ["ninja": "exit 0"])
    try await fixture.cube.updateBundle("ninja", targetVersion: version)
  }
  let before = try await fixture.cube.toolStatus()
  let active = try #require(before.buildBundles.first { $0.name == "ninja" })
  let previous = try #require(before.previousBundles.first)
  try await fixture.cube.removeObsoleteBundles(before.obsoleteBundles + [previous, active])
  let cleaned = try await fixture.cube.toolStatus()
  #expect(cleaned.buildBundles.contains(active))
  #expect(cleaned.previousBundles == [previous])
  #expect(cleaned.obsoleteBundles.isEmpty)

  let previousRoot = try #require(previous.path)
  try writeExecutable(previousRoot.appendingPathComponent("bin/ninja"), body: "exit 1")
  await #expect(throws: TekmorError.self) {
    try await fixture.cube.restorePreviousBundle(previous, replacing: active)
  }
  let after = try await fixture.cube.toolStatus()
  #expect(after.buildBundles.contains(active))
  #expect(after.buildIssue == nil)
}

@MainActor
@Test func cleanupMakesTheOnlyUsableVersionRestorablePastABrokenIntermediate() async throws {
  let fixture = try WorkflowFixture()
  defer { fixture.remove() }
  for version in ["2.0", "3.0"] {
    try fixture.addRelease("ninja", version: version, executables: ["ninja": "exit 0"])
    try await fixture.cube.updateBundle("ninja", targetVersion: version)
  }
  for version in ["2.0", "3.0"] {
    try writeExecutable(
      fixture.project.appendingPathComponent("bundles/ninja/\(version)/bin/ninja"),
      body: "exit 1")
  }
  let broken = try await fixture.cube.toolStatus()
  #expect(broken.buildIssue?.contains("ninja") == true)
  #expect(broken.previousBundles.isEmpty)
  #expect(broken.obsoleteBundles.map(\.id) == ["ninja@2.0:aarch64-darwin"])

  try await fixture.cube.removeObsoleteBundles(broken.obsoleteBundles)
  let readyToRestore = try await fixture.cube.toolStatus()
  let current = try #require(readyToRestore.buildBundles.first { $0.name == "ninja" })
  let previous = try #require(readyToRestore.previousBundles.first)
  #expect(previous.version == "1.0")
  try await fixture.cube.restorePreviousBundle(previous, replacing: current)
  let restored = try await fixture.cube.toolStatus()
  #expect(restored.buildBundles.contains(previous))
  #expect(restored.buildIssue == nil)
}

extension WorkflowFixture {
  fileprivate func addRelease(
    _ name: String, version: String, executables: [String: String], brokenResolve: Bool = false
  ) throws {
    let release = project.appendingPathComponent("releases/\(name)/\(version)")
    let bin = release.appendingPathComponent("bin")
    try FileManager.default.createDirectory(at: bin, withIntermediateDirectories: true)
    for (executable, body) in executables {
      try writeExecutable(bin.appendingPathComponent(executable), body: body)
    }
    try JSONSerialization.data(withJSONObject: [
      "name": name, "version": version, "platform": "aarch64-darwin",
      "brokenResolve": brokenResolve,
    ]).write(to: release.appendingPathComponent("CubeBundle.json"))
  }
}

@MainActor
@Test func workflowRequiresManualToolPreparationBeforeInvokingCube() async throws {
  let fixture = try WorkflowFixture()
  defer { fixture.remove() }
  let host = WorkflowHost(connection: .swd(fixture.probe))
  host.toolsAvailable = false
  await #expect(throws: TekmorError.self) {
    try await fixture.workflow.execute(
      .build, context: fixture.context(), interaction: host)
  }
  #expect(host.steps == ["tools"])
  #expect(
    !FileManager.default.fileExists(atPath: fixture.project.appendingPathComponent("commands").path)
  )
}

@MainActor
@Test func workflowInspectsBuildsAndFlashesInOrder() async throws {
  let fixture = try WorkflowFixture()
  defer { fixture.remove() }
  let host = WorkflowHost(connection: .swd(fixture.probe))
  let workflow = fixture.workflow

  let inspect = try await workflow.execute(.inspect, context: fixture.context(), interaction: host)
  #expect(inspect == .inspected(1))
  #expect(host.targets == ["Blink"])
  #expect(host.selectedTarget == "Blink")
  #expect(
    !FileManager.default.fileExists(
      atPath: fixture.project.appendingPathComponent("tekmor.json").path))
  #expect(host.steps == ["tools"])

  host.steps = []
  let result = try await workflow.execute(
    .run, context: fixture.context(), interaction: host)
  #expect(result == .flashed)
  #expect(
    host.steps == [
      "tools", "select", "build", "artifact", "read", "write", "write ended",
      "verified", "reset", "reset confirmed",
    ])
  #expect(host.selectedTarget == "Blink")
  #expect(
    !FileManager.default.fileExists(
      atPath: fixture.project.appendingPathComponent("tekmor.json").path))
  let commands = try fixture.commands().split(separator: "\n").filter {
    $0.hasPrefix("programmer ")
  }
  try #require(commands.count == 4)
  #expect(commands[0].contains("mode=HOTPLUG"))
  #expect(commands[1].contains("mode=HOTPLUG"))
  #expect(commands[2].contains("mode=NORMAL") && commands[2].contains(" -w "))
  #expect(commands[3].hasSuffix(" -rst"))
}

@MainActor
@Test func workflowStopsOnBuildFailureAndChangedTarget() async throws {
  let fixture = try WorkflowFixture()
  defer { fixture.remove() }
  let host = WorkflowHost(connection: .swd(fixture.probe))
  let workflow = fixture.workflow

  let build = try await workflow.execute(
    .build, context: fixture.context(), interaction: host)
  guard case .built(let previous) = build else {
    Issue.record("Expected a built artifact")
    return
  }

  let buildFailure = fixture.project.appendingPathComponent("fail-build")
  try Data().write(to: buildFailure)
  host.steps = []
  await #expect(throws: TekmorError.self) {
    try await workflow.execute(.run, context: fixture.context(), interaction: host)
  }
  #expect(FileManager.default.fileExists(atPath: previous.path))
  #expect(host.artifact == nil)
  #expect(host.steps == ["tools", "select", "build"])
  try FileManager.default.removeItem(at: buildFailure)

  host.steps = []
  host.afterChipRead = {
    do {
      try Data().write(to: fixture.project.appendingPathComponent("changed-target"))
    } catch {
      Issue.record(error)
    }
  }
  await #expect(throws: TekmorError.self) {
    try await workflow.execute(.run, context: fixture.context(), interaction: host)
  }
  #expect(host.steps.suffix(3) == ["read", "write", "write ended"])
  #expect(!(try fixture.commands()).contains(" -w "))
  #expect(!host.writing)
}

@MainActor
@Test func workflowBuildsAndStartsVerifiedUARTApplication() async throws {
  let fixture = try WorkflowFixture()
  defer { fixture.remove() }
  let host = WorkflowHost(
    connection: .uart(SerialDevice(id: "/dev/fake", label: "UART", registryID: 1)))
  let result = try await fixture.workflow.execute(
    .run, context: fixture.context(method: .uart), interaction: host)
  #expect(result == .flashed)
  #expect(
    host.steps == [
      "tools", "select", "build", "artifact", "read", "write", "write ended", "verified",
      "start", "started",
    ])
  #expect(host.preparedConnections == [host.connection])
  #expect(host.progress == .init(write: .verified))
  #expect(!host.writing)
  let commands = try fixture.commands()
  #expect(!commands.contains(" -rst"))
  #expect(commands.contains("noinit=1 --start 0x08000000"))
}

@MainActor
@Test func workflowKeepsVerifiedWriteWhenUARTStartIsUnconfirmed() async throws {
  let fixture = try WorkflowFixture()
  defer { fixture.remove() }
  try Data().write(to: fixture.project.appendingPathComponent("fail-start"))
  let host = WorkflowHost(
    connection: .uart(SerialDevice(id: "/dev/fake", label: "UART", registryID: 1)))
  let result = try await fixture.workflow.execute(
    .flash(fixture.image, address: nil, standalone: true),
    context: fixture.context(method: .uart), interaction: host)
  #expect(result == .flashed)
  #expect(
    host.steps == [
      "tools", "select", "read", "write", "write ended", "verified", "start",
    ])
  #expect(host.progress == .init(write: .verified))
  #expect(!host.writing)
  #expect(!(try fixture.commands()).contains(" -rst"))
}

@MainActor
@Test func workflowResetsAndErasesWithoutBuildingOrFlashingAnImage() async throws {
  let fixture = try WorkflowFixture()
  defer { fixture.remove() }
  let host = WorkflowHost(connection: .swd(fixture.probe))
  let reset = try await fixture.workflow.execute(
    .resetTarget, context: fixture.context(), interaction: host)
  #expect(reset == .targetReset)
  #expect(host.steps == ["tools", "select", "read", "target reset"])
  host.steps = []
  let chip = try await fixture.programmer.read(host.connection)
  let confirmed = STM32Workflow.ConfirmedTarget(connection: host.connection, chip: chip)
  let erase = try await fixture.workflow.execute(
    .eraseFlash, context: fixture.context(confirmedTarget: confirmed), interaction: host)
  #expect(erase == .flashErased)
  #expect(host.steps == ["tools", "select", "read", "erase", "write ended"])
  #expect(!host.writing)
  #expect(host.preparedConnections == [host.connection, host.connection])
  let commands = try fixture.commands()
  #expect(commands.contains("mode=NORMAL sn=SERIAL -e all"))
  #expect(commands.contains(" -rst"))
  #expect(!commands.contains("cmake --build"))
  #expect(!commands.contains(" -w "))
}

@MainActor
@Test(arguments: [false, true])
func workflowRejectsChipChangedSinceConfirmation(erase: Bool) async throws {
  let fixture = try WorkflowFixture()
  defer { fixture.remove() }
  let host = WorkflowHost(connection: .swd(fixture.probe))
  let chip = try await fixture.programmer.identifyTarget(host.connection)
  let confirmed = STM32Workflow.ConfirmedTarget(connection: host.connection, chip: chip)
  try Data().write(to: fixture.project.appendingPathComponent("changed-target"))
  let action: STM32Workflow.Action =
    erase ? .eraseFlash : .flash(fixture.image, address: nil, standalone: true)

  await #expect(throws: TekmorError.self) {
    try await fixture.workflow.execute(
      action, context: fixture.context(confirmedTarget: confirmed), interaction: host)
  }
  #expect(host.steps == ["tools", "select", "read"])
  let commands = try fixture.commands()
  #expect(!commands.contains(" -w "))
  #expect(!commands.contains(" -e all"))
}

@MainActor
@Test func confirmedUARTFlashReusesTheIdentifiedBootloaderSession() async throws {
  let fixture = try WorkflowFixture()
  defer { fixture.remove() }
  let host = WorkflowHost(
    connection: .uart(SerialDevice(id: "/dev/fake", label: "UART", registryID: 1)))
  let chip = try await fixture.programmer.identifyTarget(host.connection)
  let confirmed = STM32Workflow.ConfirmedTarget(connection: host.connection, chip: chip)
  try Data().write(to: fixture.project.appendingPathComponent("uart-already-synced"))

  let outcome = try await fixture.workflow.execute(
    .flash(fixture.image, address: nil, standalone: true),
    context: fixture.context(method: .uart, confirmedTarget: confirmed), interaction: host)
  #expect(outcome == .flashed)
  #expect(host.steps.last == "started")
}

@MainActor
@Test func workflowDoesNotEraseWhenTargetChangesAfterRead() async throws {
  let fixture = try WorkflowFixture()
  defer { fixture.remove() }
  let host = WorkflowHost(connection: .swd(fixture.probe))
  host.afterChipRead = {
    do {
      try Data().write(to: fixture.project.appendingPathComponent("changed-target"))
    } catch {
      Issue.record(error)
    }
  }
  await #expect(throws: TekmorError.self) {
    try await fixture.workflow.execute(.eraseFlash, context: fixture.context(), interaction: host)
  }
  #expect(!host.writing)
  #expect(!(try fixture.commands()).contains(" -e all"))
}

@MainActor
@Test(arguments: [false, true])
func workflowStopsWhenTheSelectedPresetIsUnavailable(flash: Bool) async throws {
  let fixture = try WorkflowFixture()
  defer { fixture.remove() }
  let host = WorkflowHost(connection: .swd(fixture.probe))
  var configuration = ProjectConfiguration()
  configuration.flash = .swd
  configuration.cmake = CMakeSettings(configurePreset: "Release", target: "Blink")
  let context = STM32Workflow.Context(
    project: fixture.project, configuration: configuration, cube: fixture.cube)

  await #expect(throws: TekmorError.self) {
    try await fixture.workflow.execute(flash ? .run : .build, context: context, interaction: host)
  }
  #expect(host.presets == ["Debug"])
  #expect(host.selectedPreset == "Release")
  let commands = try fixture.commands()
  #expect(!commands.contains(" --preset "))
  #expect(!commands.contains("cmake --build"))
  #expect(!commands.contains("programmer "))
}

@MainActor
@Test func workflowDoesNotBuildTheOnlyRemainingTargetWhenSelectionDisappears() async throws {
  let fixture = try WorkflowFixture()
  defer { fixture.remove() }
  let host = WorkflowHost(connection: .swd(fixture.probe))
  var configuration = ProjectConfiguration()
  configuration.flash = .swd
  configuration.cmake = CMakeSettings(configurePreset: "Debug", target: "Other")
  let context = STM32Workflow.Context(
    project: fixture.project, configuration: configuration, cube: fixture.cube)

  let result = try await fixture.workflow.execute(.run, context: context, interaction: host)
  #expect(result == .awaitingTarget)
  #expect(host.targets == ["Blink"])
  #expect(host.selectedTarget == nil)
  let commands = try fixture.commands()
  #expect(!commands.contains("cmake --build"))
  #expect(!commands.contains("programmer "))
}

@MainActor
@Test func multipleCMakeTargetsRequireOrPreserveAnExplicitSelection() async throws {
  let fixture = try WorkflowFixture()
  defer { fixture.remove() }
  try Data().write(to: fixture.project.appendingPathComponent("multiple-targets"))
  let host = WorkflowHost(connection: .swd(fixture.probe))
  let initial = try await fixture.workflow.execute(
    .inspect, context: fixture.context(), interaction: host)
  #expect(initial == .inspected(2))
  #expect(host.targets == ["Blink", "Other"])
  #expect(host.selectedTarget == nil)

  var configuration = ProjectConfiguration()
  configuration.cmake.target = "Other"
  let context = STM32Workflow.Context(
    project: fixture.project, configuration: configuration, cube: fixture.cube)
  _ = try await fixture.workflow.execute(.inspect, context: context, interaction: host)
  #expect(host.selectedTarget == "Other")
}

@MainActor
@Test func workflowStopsAfterTimedOutWriteEvenWhenFirmwareWasVerified() async throws {
  let fixture = try WorkflowFixture()
  defer { fixture.remove() }
  try Data().write(to: fixture.project.appendingPathComponent("hang-write"))
  let host = WorkflowHost(connection: .swd(fixture.probe))
  await #expect(throws: FlashFailure.self) {
    try await fixture.workflow.execute(
      .flash(fixture.image, address: nil, standalone: false),
      context: fixture.context(), interaction: host)
  }
  #expect(host.steps.suffix(3) == ["write", "write ended", "verified"])
  #expect(host.progress == .init(write: .verified))
  #expect(!host.writing)
  #expect(!(try fixture.commands()).contains(" -rst"))
}

@MainActor
private final class WorkflowHost: STM32Workflow.Interaction {
  let connection: ChipConnection
  var steps: [String] = []
  var presets: [String] = []
  var selectedPreset: String?
  var targets: [String] = []
  var selectedTarget: String?
  var artifact: URL?
  var progress: FlashProgress?
  var writing = false
  var afterChipRead: (() -> Void)?
  var preparedConnections: [ChipConnection] = []

  init(connection: ChipConnection) { self.connection = connection }

  func selectFlashConnection(for method: FlashMethod) throws -> (
    connection: ChipConnection, probeCount: Int
  ) {
    steps.append("select")
    #expect(connection.flashMethod == method)
    return (connection, 1)
  }

  var toolsAvailable = true

  func checkTools(build: Bool, programmer: Bool) async throws {
    steps.append("tools")
    if !toolsAvailable { throw TekmorError("Prepare tools first") }
  }

  func prepareProgrammerConnection(_ connection: ChipConnection) async throws {
    preparedConnections.append(connection)
  }

  func receive(_ event: STM32Workflow.Event) {
    switch event {
    case .presets(let names, let selected):
      presets = names
      selectedPreset = selected
    case .targets(let names, let selected):
      targets = names
      selectedTarget = selected
    case .clearArtifact: artifact = nil
    case .builtArtifact(let value, _):
      artifact = value
      steps.append("artifact")
    case .stage(.building): steps.append("build")
    case .stage(.readingChip): steps.append("read")
    case .stage(.writing):
      writing = true
      steps.append("write")
    case .stage(.resetting): steps.append("reset")
    case .stage(.resettingTarget): steps.append("target reset")
    case .stage(.startingApplication): steps.append("start")
    case .applicationStarted: steps.append("started")
    case .stage(.erasing):
      writing = true
      steps.append("erase")
    case .chipRead: afterChipRead?()
    case .writeEnded:
      writing = false
      steps.append("write ended")
    case .flashProgress(let value):
      progress = value
      if value.write == .verified {
        steps.append(value.reset == .confirmed ? "reset confirmed" : "verified")
      }
    default: break
    }
  }
}
