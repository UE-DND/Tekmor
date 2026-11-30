import Foundation
import OSLog
import Observation
import Sparkle

@MainActor
@Observable
final class AppUpdater: NSObject {
  enum Status: Equatable {
    case unavailable, idle, checking
    case downloading(received: UInt64, expected: UInt64?)
    case verifying, waitingToRestart, installing
    case failed(Failure)
  }

  enum Failure: Equatable {
    case configuration, check, incompatible, verification, location, installation
  }

  enum Availability: Equatable {
    case upToDate
    case downloadable(String)
    case announcement(version: String, url: URL?)
  }

  private(set) var status = Status.unavailable
  private(set) var availability: Availability?
  private(set) var automaticallyChecks = false
  private(set) var sessionInProgress = false
  private(set) var canCancelDownload = false
  private(set) var foregroundTaskRunning = false

  var isConfigured: Bool { status != .unavailable && status != .failed(.configuration) }
  var canCheck: Bool { isConfigured && !sessionInProgress }
  var canRestart: Bool {
    status == .waitingToRestart && !foregroundTaskRunning && !requestedTermination
      && (readyReply != nil || retryTermination != nil)
  }
  var canRetryQuit: Bool {
    status == .installing && !foregroundTaskRunning && retryTermination != nil && !retryIssued
  }

  // Sparkle retains its user driver. The application delegate owns the updater itself.
  @ObservationIgnored private weak var updater: SPUUpdater?
  @ObservationIgnored private var sessionObservation: NSKeyValueObservation?
  @ObservationIgnored private var requestedVersion: String?
  @ObservationIgnored private var cancelDownload: (() -> Void)?
  private var readyReply: ((SPUUserUpdateChoice) -> Void)?
  private var retryTermination: (() -> Void)?
  @ObservationIgnored private var needsManualRestart = false
  private var requestedTermination = false
  private var retryIssued = false

  private static let logger = Logger(
    subsystem: "com.uednd.tekmor", category: "Updates")

  func start() -> SPUUpdater? {
    let updater = SPUUpdater(
      hostBundle: .main, applicationBundle: .main, userDriver: self, delegate: self)
    do {
      try updater.start()
    } catch {
      Self.logger.error("Could not start the updater: \(error.localizedDescription)")
      status = .failed(.configuration)
      return nil
    }

    self.updater = updater
    automaticallyChecks = updater.automaticallyChecksForUpdates
    status = .idle
    sessionObservation = updater.observe(\.sessionInProgress, options: [.initial, .new]) {
      [weak self] _, change in
      // Sparkle changes its session state on the main thread.
      let inProgress = change.newValue ?? false
      MainActor.assumeIsolated { self?.sessionInProgress = inProgress }
    }

    if automaticallyChecks {
      updater.checkForUpdatesInBackground()
    }
    return updater
  }

  func setAutomaticallyChecks(_ enabled: Bool) {
    guard let updater else { return }
    updater.automaticallyChecksForUpdates = enabled
    automaticallyChecks = updater.automaticallyChecksForUpdates
  }

  func check(installing version: String? = nil) {
    guard let updater, canCheck, !updater.sessionInProgress, updater.canCheckForUpdates else {
      return
    }
    guard beginCheck(installing: version) else { return }
    updater.checkForUpdates()
  }

  func beginCheck(installing version: String?) -> Bool {
    if let version, availability != .downloadable(version) { return false }
    requestedVersion = version
    needsManualRestart = version != nil && foregroundTaskRunning
    status = .checking
    return true
  }

  func setForegroundTaskRunning(_ running: Bool) {
    foregroundTaskRunning = running
    if running, requestedVersion != nil {
      needsManualRestart = true
      if requestedTermination {
        status = .waitingToRestart
      }
    }
  }

  func shouldAllowTermination() -> Bool {
    guard requestedTermination, needsManualRestart else { return true }
    didRefuseTermination()
    return false
  }

  func didRefuseTermination() {
    guard requestedTermination else { return }
    requestedTermination = false
    needsManualRestart = true
    retryIssued = false
    status = .waitingToRestart
  }

  func cancel() {
    guard canCancelDownload else { return }
    canCancelDownload = false
    cancelDownload?()
    cancelDownload = nil
  }

  func restart() {
    guard canRestart || canRetryQuit else { return }
    needsManualRestart = false
    status = .installing
    requestedTermination = true
    if let readyReply {
      self.readyReply = nil
      readyReply(.install)
    } else {
      // Sparkle permits reusing its retry block. Allow one call per refused quit request.
      retryIssued = true
      retryTermination?()
    }
  }

  func updateChoice(
    for result: Availability, userInitiated: Bool, stage: SPUUserUpdateStage
  ) -> SPUUserUpdateChoice {
    availability = result
    // End discovery sessions promptly so Sparkle can schedule the next check.
    guard userInitiated, let requestedVersion, result == .downloadable(requestedVersion) else {
      return .dismiss
    }
    status = stage == .installing ? .installing : .downloading(received: 0, expected: nil)
    return .install
  }

  private func finish(with error: Error?) {
    let hadInstallRequest = requestedVersion != nil
    requestedVersion = nil
    cancelDownload = nil
    canCancelDownload = false
    readyReply = nil
    retryTermination = nil
    needsManualRestart = false
    requestedTermination = false
    retryIssued = false

    guard let error = error as NSError? else {
      status = .idle
      return
    }
    Self.logger.info("Update session ended: \(error.localizedDescription)")
    switch error.sparkleCode {
    case .noUpdateError:
      availability = nil
      let reason = (error.userInfo[SPUNoUpdateFoundReasonKey] as? NSNumber)
        .flatMap { SPUNoUpdateFoundReason(rawValue: $0.int32Value) }
      switch reason {
      case .onLatestVersion, .onNewerThanLatestVersion:
        availability = .upToDate
        status = .idle
      case .systemIsTooOld, .systemIsTooNew, .hardwareDoesNotSupportARM64:
        status = .failed(.incompatible)
      default:
        status = .failed(.check)
      }
    case .installationCanceledError, .installationAuthorizeLaterError:
      status = .idle
    case .runningFromDiskImageError, .runningTranslocated, .installationWriteNoPermissionError:
      status = .failed(.location)
    case .appcastParseError, .signatureError, .validationError, .notValidUpdateError:
      status = .failed(.verification)
    case .installationError, .unarchivingError:
      // Sparkle preserves archive signature failures underneath its generic installer errors.
      var cause = error
      while let underlying = cause.userInfo[NSUnderlyingErrorKey] as? NSError {
        switch underlying.sparkleCode {
        case .signatureError, .validationError, .notValidUpdateError:
          status = .failed(.verification)
          return
        default:
          cause = underlying
        }
      }
      fallthrough
    default:
      status = .failed(hadInstallRequest ? .installation : .check)
    }
  }
}

extension NSError {
  fileprivate var sparkleCode: SUError? {
    guard domain == SUSparkleErrorDomain, let value = Int32(exactly: code) else { return nil }
    return SUError(rawValue: value)
  }
}

extension AppUpdater: SPUUpdaterDelegate, SPUUserDriver {
  func updater(
    _ updater: SPUUpdater, didFinishUpdateCycleFor updateCheck: SPUUpdateCheck, error: Error?
  ) {
    finish(with: error)
  }

  func updater(_ updater: SPUUpdater, shouldDownloadReleaseNotesForUpdate update: SUAppcastItem)
    -> Bool
  {
    false
  }

  func show(
    _ request: SPUUpdatePermissionRequest, reply: @escaping (SUUpdatePermissionResponse) -> Void
  ) {
    reply(
      SUUpdatePermissionResponse(
        automaticUpdateChecks: automaticallyChecks, sendSystemProfile: false))
  }

  func showUserInitiatedUpdateCheck(cancellation: @escaping () -> Void) {
    status = .checking
  }

  func showUpdateFound(
    with item: SUAppcastItem, state: SPUUserUpdateState,
    reply: @escaping (SPUUserUpdateChoice) -> Void
  ) {
    let result: Availability =
      item.isInformationOnlyUpdate
      ? .announcement(version: item.displayVersionString, url: item.infoURL)
      : .downloadable(item.versionString)
    let choice = updateChoice(for: result, userInitiated: state.userInitiated, stage: state.stage)
    if choice == .install, state.stage == .installing {
      showReady(toInstallAndRelaunch: reply)
    } else {
      reply(choice)
    }
  }

  func showUpdateReleaseNotes(with downloadData: SPUDownloadData) {}
  func showUpdateReleaseNotesFailedToDownloadWithError(_ error: Error) {}

  func showUpdateNotFoundWithError(_ error: Error, acknowledgement: @escaping () -> Void) {
    acknowledgement()
  }

  func showUpdaterError(_ error: Error, acknowledgement: @escaping () -> Void) {
    acknowledgement()
  }

  func showDownloadInitiated(cancellation: @escaping () -> Void) {
    cancelDownload = cancellation
    canCancelDownload = true
    status = .downloading(received: 0, expected: nil)
  }

  func showDownloadDidReceiveExpectedContentLength(_ expectedContentLength: UInt64) {
    guard case .downloading(let received, _) = status else { return }
    status = .downloading(
      received: received, expected: expectedContentLength > 0 ? expectedContentLength : nil)
  }

  func showDownloadDidReceiveData(ofLength length: UInt64) {
    guard case .downloading(let received, let expected) = status else { return }
    status = .downloading(received: received + length, expected: expected)
  }

  func showDownloadDidStartExtractingUpdate() {
    cancelDownload = nil
    canCancelDownload = false
    status = .verifying
  }

  func showExtractionReceivedProgress(_ progress: Double) {}

  func showReady(toInstallAndRelaunch reply: @escaping (SPUUserUpdateChoice) -> Void) {
    guard requestedVersion != nil else {
      reply(.skip)
      return
    }
    if needsManualRestart {
      readyReply = reply
      status = .waitingToRestart
      return
    }
    status = .installing
    requestedTermination = true
    reply(.install)
  }

  func showInstallingUpdate(
    withApplicationTerminated applicationTerminated: Bool,
    retryTerminatingApplication: @escaping () -> Void
  ) {
    retryTermination = applicationTerminated ? nil : retryTerminatingApplication
    status = !applicationTerminated && needsManualRestart ? .waitingToRestart : .installing
  }

  func showUpdateInstalledAndRelaunched(_ relaunched: Bool, acknowledgement: @escaping () -> Void) {
    availability = nil
    acknowledgement()
  }

  func dismissUpdateInstallation() {}
}
