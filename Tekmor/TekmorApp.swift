import AppKit
import Sparkle
import SwiftUI
import TekmorCore

@main
struct TekmorApp: App {
  @NSApplicationDelegateAdaptor(TekmorDelegate.self) private var delegate

  var body: some Scene {
    let workspace = delegate.workspace
    let l10n = workspace.l10n

    Window("Tekmor", id: "workspace") {
      MainSplitView(workspace: workspace)
        .environment(\.l10n, l10n)
        .environment(\.locale, workspace.locale)
        .focusedSceneValue(workspace)
        .frame(minWidth: 880, minHeight: 560)
        .task {
          guard !Workspace.isHostingAppTests else { return }
          workspace.refreshDevices()
          let monitor = DeviceMonitor {
            Task { @MainActor in
              workspace.refreshDevices()
            }
          }
          defer { monitor.stop() }
          while !Task.isCancelled {
            let interval: Duration =
              workspace.isWaitingSerialReconnect ? .seconds(2) : .seconds(10)
            try? await Task.sleep(for: interval)
            guard !Task.isCancelled else { break }
            workspace.refreshDevices()
          }
        }
    }
    .windowStyle(.titleBar)
    .windowToolbarStyle(.unified)
    .defaultSize(width: 1120, height: 720)
    .commands { WorkspaceCommands(l10n: l10n) }

    Settings {
      SettingsView(workspace: workspace)
        .environment(\.l10n, l10n)
        .environment(\.locale, workspace.locale)
    }
  }
}

@MainActor
final class TekmorDelegate: NSObject, NSApplicationDelegate {
  let workspace = Workspace()
  private var sparkleUpdater: SPUUpdater?

  func applicationDidFinishLaunching(_ notification: Notification) {
    #if !DEBUG
      sparkleUpdater = workspace.appUpdater.start()
    #endif
  }

  func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
    guard canTerminate() else { return .terminateCancel }
    guard workspace.stopTerminalsForQuit() else { return .terminateNow }
    Task { @MainActor in
      // Let SwiftTerm finish releasing the PTY and escalate if the shell ignores SIGTERM.
      try? await Task.sleep(for: .milliseconds(250))
      sender.reply(toApplicationShouldTerminate: canTerminate())
    }
    return .terminateLater
  }

  private func canTerminate() -> Bool {
    guard workspace.appUpdater.shouldAllowTermination() else { return false }
    guard workspace.requestQuit() else {
      workspace.appUpdater.didRefuseTermination()
      return false
    }
    return true
  }
}
