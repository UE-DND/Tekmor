import AppKit
import Sparkle
import Testing

@testable import Tekmor

@MainActor
struct AppUpdaterTests {
  let model = AppUpdater()

  private var engine: SPUUpdater {
    SPUUpdater(hostBundle: .main, applicationBundle: .main, userDriver: model, delegate: model)
  }

  private func testDelegate() throws -> TekmorDelegate {
    try #require(Workspace.isHostingAppTests)
    return TekmorDelegate()
  }

  private func discoverAndRequest(_ version: String, using model: AppUpdater) throws {
    _ = model.updateChoice(for: .downloadable(version), userInitiated: false, stage: .notDownloaded)
    try #require(model.beginCheck(installing: version))
  }

  @Test func backgroundDiscoveryReplacesUpToDateResult() {
    let engine = self.engine
    let noUpdate = NSError(
      domain: SUSparkleErrorDomain, code: Int(SUError.noUpdateError.rawValue),
      userInfo: [SPUNoUpdateFoundReasonKey: SPUNoUpdateFoundReason.onLatestVersion.rawValue])
    model.updater(engine, didFinishUpdateCycleFor: .updates, error: noUpdate)
    #expect(model.availability == .upToDate)

    let choice = model.updateChoice(
      for: .downloadable("2.0"), userInitiated: false, stage: .notDownloaded)
    model.updater(engine, didFinishUpdateCycleFor: .updatesInBackground, error: nil)
    #expect(choice == .dismiss)
    #expect(model.availability == .downloadable("2.0"))
    #expect(model.status == .idle)
  }

  @Test func installRequestRequiresTheVersionTheUserAccepted() throws {
    try #require(model.beginCheck(installing: nil))
    #expect(
      model.updateChoice(for: .downloadable("2.0"), userInitiated: true, stage: .notDownloaded)
        == .dismiss)
    #expect(!model.beginCheck(installing: "1.0"))
    try #require(model.beginCheck(installing: "2.0"))
    #expect(
      model.updateChoice(for: .downloadable("2.0"), userInitiated: false, stage: .downloaded)
        == .dismiss)
    #expect(
      model.updateChoice(for: .downloadable("2.1"), userInitiated: true, stage: .notDownloaded)
        == .dismiss)
    #expect(model.availability == .downloadable("2.1"))
  }

  @Test func informationOnlyUpdateReplacesDownloadAndKeepsItsLink() throws {
    let url = try #require(URL(string: "https://example.com/releases/2.0"))
    let notice = AppUpdater.Availability.announcement(version: "2.0", url: url)
    try discoverAndRequest("2.0", using: model)
    let choice = model.updateChoice(for: notice, userInitiated: true, stage: .notDownloaded)
    model.updater(engine, didFinishUpdateCycleFor: .updates, error: nil)
    #expect(choice == .dismiss)
    #expect(model.availability == notice)
    #expect(!model.beginCheck(installing: "2.0"))
    #expect(model.status == .idle)
  }

  @Test func downloadProgressAndCancellationEndAtExtraction() {
    var cancellations = 0
    model.showDownloadInitiated { cancellations += 1 }
    model.showDownloadDidReceiveExpectedContentLength(0)
    model.showDownloadDidReceiveData(ofLength: 3)
    #expect(model.status == .downloading(received: 3, expected: nil))
    model.showDownloadDidReceiveExpectedContentLength(12)
    model.showDownloadDidReceiveData(ofLength: 5)
    #expect(model.status == .downloading(received: 8, expected: 12))
    model.cancel()
    model.cancel()
    #expect(cancellations == 1)
    #expect(!model.canCancelDownload)

    model.showDownloadInitiated { cancellations += 1 }
    model.showDownloadDidStartExtractingUpdate()
    model.cancel()
    #expect(cancellations == 1)
    #expect(!model.canCancelDownload)
    #expect(model.status == .verifying)
  }

  @Test func idleInstallationCanRelaunchImmediately() throws {
    try discoverAndRequest("2.0", using: model)
    let choice = model.updateChoice(
      for: .downloadable("2.0"), userInitiated: true, stage: .downloaded)
    #expect(choice == .install)
    var replies: [SPUUserUpdateChoice] = []
    model.showReady { replies.append($0) }
    #expect(replies == [.install])
    #expect(model.status == .installing)
    #expect(model.shouldAllowTermination())
  }

  @Test(arguments: [true, false])
  func foregroundWorkRequiresExplicitRestart(wasRunningAtInstallRequest: Bool) throws {
    model.setForegroundTaskRunning(wasRunningAtInstallRequest)
    try discoverAndRequest("2.0", using: model)
    _ = model.updateChoice(for: .downloadable("2.0"), userInitiated: true, stage: .notDownloaded)
    model.setForegroundTaskRunning(true)
    if !wasRunningAtInstallRequest { model.setForegroundTaskRunning(false) }

    var replies: [SPUUserUpdateChoice] = []
    model.showReady { replies.append($0) }
    #expect(model.status == .waitingToRestart)
    #expect(model.canRestart == !wasRunningAtInstallRequest)
    if wasRunningAtInstallRequest {
      model.restart()
      model.setForegroundTaskRunning(false)
    }
    #expect(replies.isEmpty)
    #expect(model.canRestart)
    model.restart()
    model.restart()
    #expect(replies == [.install])
    #expect(model.shouldAllowTermination())
  }

  @Test func foregroundWorkStartingAfterRelaunchRequestVetoesTheQuit() throws {
    let delegate = try testDelegate()
    let updater = delegate.workspace.appUpdater
    try discoverAndRequest("2.0", using: updater)
    updater.showReady { #expect($0 == .install) }
    updater.setForegroundTaskRunning(true)
    #expect(delegate.applicationShouldTerminate(.shared) == .terminateCancel)

    var retries = 0
    updater.showInstallingUpdate(withApplicationTerminated: false) { retries += 1 }
    #expect(updater.status == .waitingToRestart)
    updater.restart()
    updater.setForegroundTaskRunning(false)
    #expect(retries == 0)
    #expect(updater.canRestart)
    updater.restart()
    updater.restart()
    #expect(retries == 1)
    updater.setForegroundTaskRunning(true)
    #expect(delegate.applicationShouldTerminate(.shared) == .terminateCancel)
    updater.setForegroundTaskRunning(false)
    updater.restart()
    #expect(retries == 2)
    #expect(delegate.applicationShouldTerminate(.shared) == .terminateNow)
  }

  @Test func updateQuitHonorsFlashWriteProtection() throws {
    let delegate = try testDelegate()
    let updater = delegate.workspace.appUpdater
    try discoverAndRequest("2.0", using: updater)
    updater.showReady { #expect($0 == .install) }
    delegate.workspace.receive(.stage(.writing))
    #expect(delegate.applicationShouldTerminate(.shared) == .terminateCancel)
    #expect(updater.status == .waitingToRestart)
    var retries = 0
    updater.showInstallingUpdate(withApplicationTerminated: false) { retries += 1 }
    delegate.workspace.receive(.writeEnded)
    updater.restart()
    #expect(retries == 1)
    #expect(delegate.applicationShouldTerminate(.shared) == .terminateNow)
  }

  @Test func failedUpdateClearsThePendingRestart() throws {
    try discoverAndRequest("2.0", using: model)
    model.setForegroundTaskRunning(true)
    var replies: [SPUUserUpdateChoice] = []
    model.showReady { replies.append($0) }
    let error = NSError(domain: SUSparkleErrorDomain, code: Int(SUError.signatureError.rawValue))
    model.updater(engine, didFinishUpdateCycleFor: .updates, error: error)
    model.setForegroundTaskRunning(false)
    model.restart()
    #expect(model.status == .failed(.verification))
    #expect(!model.canRestart)
    #expect(replies.isEmpty)
  }

  @Test(
    arguments: [SUError.installationError, .unarchivingError],
    [SUError.validationError, .signatureError])
  func nestedArchiveVerificationFailure(
    outerCode: SUError, underlyingCode: SUError
  ) throws {
    try discoverAndRequest("2.0", using: model)
    let verification = NSError(domain: SUSparkleErrorDomain, code: Int(underlyingCode.rawValue))
    let installer = NSError(
      domain: SUSparkleErrorDomain, code: Int(SUError.installationError.rawValue),
      userInfo: [NSUnderlyingErrorKey: verification])
    let error = NSError(
      domain: SUSparkleErrorDomain, code: Int(outerCode.rawValue),
      userInfo: [NSUnderlyingErrorKey: installer])
    model.updater(engine, didFinishUpdateCycleFor: .updates, error: error)
    #expect(model.status == .failed(.verification))
  }

  @Test func corruptArchiveReportsInstallationFailure() throws {
    try discoverAndRequest("2.0", using: model)
    let error = NSError(
      domain: SUSparkleErrorDomain, code: Int(SUError.unarchivingError.rawValue),
      userInfo: [NSUnderlyingErrorKey: CocoaError(.fileReadCorruptFile)])
    model.updater(engine, didFinishUpdateCycleFor: .updates, error: error)
    #expect(model.status == .failed(.installation))
  }
}
