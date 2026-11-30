import SwiftUI

struct AppUpdateSettingsSection: View {
  let updater: AppUpdater
  @Environment(\.l10n) private var l10n

  var body: some View {
    Section(l10n.tr(.init("settings.updates.title", defaultValue: "Software Update"))) {
      if updater.isConfigured {
        Toggle(
          l10n.tr(
            .init("settings.updates.automatic", defaultValue: "Automatically Check for Updates")),
          isOn: Binding(get: { updater.automaticallyChecks }, set: updater.setAutomaticallyChecks)
        )
        if case .downloadable(let version) = updater.availability {
          Text(
            l10n.tr(
              .init("settings.updates.available", defaultValue: "Version \(version) is available."))
          )
        } else if case .announcement(let version, let url) = updater.availability {
          let title = l10n.tr(
            .init(
              "settings.updates.announcement",
              defaultValue: "Update information for version \(version)"))
          if let url {
            Link(title, destination: url)
          } else {
            Text(title)
          }
        }
      }

      statusView

      if updater.isConfigured {
        HStack {
          Button(l10n.tr(.init("settings.updates.check", defaultValue: "Check for Updates"))) {
            updater.check()
          }
          .accessibilityIdentifier("check-for-updates")
          .disabled(!updater.canCheck)

          if case .downloadable(let version) = updater.availability {
            Button(
              l10n.tr(.init("settings.updates.install", defaultValue: "Download and Install"))
            ) {
              updater.check(installing: version)
            }
            .accessibilityIdentifier("install-update")
            .disabled(!updater.canCheck)
          }

          if updater.canCancelDownload {
            Button(l10n.tr(.init("settings.updates.cancel", defaultValue: "Cancel Download"))) {
              updater.cancel()
            }
          }

          if updater.status == .waitingToRestart {
            Button(l10n.tr(.init("settings.updates.restart", defaultValue: "Restart and Install")))
            {
              updater.restart()
            }
            .accessibilityIdentifier("restart-for-update")
            .disabled(!updater.canRestart)
          } else if updater.canRetryQuit {
            Button(
              l10n.tr(.init("settings.updates.retryQuit", defaultValue: "Try Restarting Again"))
            ) {
              updater.restart()
            }
          }
        }
      }
    }
  }

  @ViewBuilder
  private var statusView: some View {
    switch updater.status {
    case .unavailable:
      status(
        .init(
          "settings.updates.unavailable", defaultValue: "Updates are available in release builds."))
    case .idle, .failed, .checking:
      if updater.sessionInProgress || updater.status == .checking {
        ProgressView(
          l10n.tr(.init("settings.updates.checking", defaultValue: "Checking for updates…"))
        )
        .controlSize(.small)
      } else if updater.status == .idle, updater.availability == .upToDate {
        status(.init("settings.updates.current", defaultValue: "Tekmor is up to date."))
      } else if case .failed(let failure) = updater.status {
        status(message(for: failure))
      }
    case .downloading(let received, let expected):
      let title = l10n.tr(
        .init("settings.updates.downloading", defaultValue: "Downloading update…"))
      if let expected {
        ProgressView(title, value: min(Double(received) / Double(expected), 1))
      } else {
        ProgressView(title)
          .controlSize(.small)
      }
    case .verifying:
      ProgressView(
        l10n.tr(
          .init("settings.updates.verifying", defaultValue: "Verifying and preparing update…"))
      )
      .controlSize(.small)
    case .waitingToRestart:
      if updater.foregroundTaskRunning {
        status(
          .init(
            "settings.updates.waitingForTask",
            defaultValue: "The update is ready. Restart after the current task finishes."))
      } else {
        status(
          .init(
            "settings.updates.readyToRestart",
            defaultValue: "The update is ready. Restart Tekmor to install it."))
      }
    case .installing:
      ProgressView(
        l10n.tr(
          .init("settings.updates.installing", defaultValue: "Installing update and restarting…"))
      )
      .controlSize(.small)
    }
  }

  private func status(_ message: LocalizedStringResource) -> some View {
    Text(l10n.tr(message))
      .foregroundStyle(.secondary)
      .fixedSize(horizontal: false, vertical: true)
  }

  private func message(for failure: AppUpdater.Failure) -> LocalizedStringResource {
    switch failure {
    case .configuration:
      .init(
        "settings.updates.error.configuration",
        defaultValue: "This build could not start the updater.")
    case .check:
      .init("settings.updates.error.check", defaultValue: "Could not check for updates. Try again.")
    case .incompatible:
      .init(
        "settings.updates.error.incompatible",
        defaultValue: "The available update is incompatible with this Mac or version of macOS.")
    case .verification:
      .init(
        "settings.updates.error.verification",
        defaultValue: "The update could not be verified. Try checking again.")
    case .location:
      .init(
        "settings.updates.error.location",
        defaultValue:
          "Tekmor cannot update in this location. Move it to an Applications folder you can write to, then reopen it."
      )
    case .installation:
      .init(
        "settings.updates.error.installation",
        defaultValue: "Could not download or install the update. Try again.")
    }
  }
}
