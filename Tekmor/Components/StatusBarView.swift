import SwiftUI
import TekmorCore

/// Bottom bar for workspace status, active console metrics, and following output.
struct StatusBarView: View {
  @Bindable var workspace: Workspace
  @State private var showingErrorDetail = false
  @Environment(\.l10n) private var l10n
  @Environment(\.workbenchTextScale) private var textScale

  var body: some View {
    ViewThatFits(in: .horizontal) {
      HStack(spacing: 10) {
        statusSummary(maxErrorWidth: hasTrailingContent ? 420 : 680)
        if hasTrailingContent {
          Spacer(minLength: 8)
          trailingContent
        }
      }

      VStack(alignment: .leading, spacing: 4) {
        statusSummary(maxErrorWidth: nil)
        if hasTrailingContent {
          narrowTrailingContent
        }
      }
    }
    .fixedSize(horizontal: false, vertical: true)
    .padding(.horizontal, 12)
    .padding(.vertical, 3)
    .frame(maxWidth: .infinity, minHeight: max(28, 16 * textScale + 12), alignment: .leading)
    .background(TekmorColor.chromeBackground)
    .onChange(of: workspace.errorMessage) {
      if workspace.errorMessage == nil {
        showingErrorDetail = false
      }
    }
  }

  private func statusSummary(maxErrorWidth: CGFloat?) -> some View {
    HStack(spacing: 8) {
      if workspace.running || workspace.errorMessage == nil {
        if let guidance = projectReadinessGuidance {
          readinessGuidanceControl(guidance)
        } else {
          statusLeading
        }
      }

      if let error = workspace.errorMessage {
        if workspace.running {
          VerticalHairline(height: 12)
        }
        errorStatusControl(error, maxWidth: maxErrorWidth)
      } else if workspace.running && (workspace.isManagingTools || !workspace.isShowingProjectArea)
      {
        Button(l10n.tr(.init("action.viewLog", defaultValue: "View Log"))) {
          if workspace.isManagingTools {
            workspace.showToolLog()
          } else {
            workspace.showBuildLog()
          }
        }
        .buttonStyle(TekmorFlatActionButtonStyle(tint: TekmorColor.brand, compact: true))
      } else if !workspace.running,
        workspace.isShowingProjectArea,
        let duration = workspace.lastBuildDuration
      {
        Text("·")
          .font(.system(size: 12 * textScale))
          .foregroundStyle(TekmorColor.textTertiary)
        Text(
          duration.formatted(
            .units(allowed: [.seconds], width: .narrow, fractionalPart: .show(length: 1)).locale(
              l10n.locale))
        )
        .font(.system(size: 12 * textScale, design: .monospaced))
        .foregroundStyle(TekmorColor.textTertiary)
      }
    }
  }

  private func errorStatusControl(_ message: String, maxWidth: CGFloat?) -> some View {
    HStack(spacing: 4) {
      errorTriggerButton(message, maxWidth: maxWidth)

      if canViewErrorLog {
        Button(l10n.tr(.init("action.viewLog", defaultValue: "View Log")), action: viewErrorLog)
          .buttonStyle(TekmorFlatActionButtonStyle(tint: TekmorColor.brand, compact: true))
      }

      Button {
        showingErrorDetail = false
        workspace.errorMessage = nil
      } label: {
        Image(systemName: "xmark")
          .font(.system(size: 10, weight: .semibold))
      }
      .buttonStyle(TekmorIconButtonStyle())
      .accessibilityLabel(l10n.tr(.init("help.dismissBanner", defaultValue: "Dismiss")))
      .help(l10n.tr(.init("help.dismissBanner", defaultValue: "Dismiss")))
    }
  }

  @ViewBuilder
  private func errorTriggerButton(_ message: String, maxWidth: CGFloat?) -> some View {
    let summary = singleLineSummary(message)
    let button = Button {
      showingErrorDetail.toggle()
    } label: {
      HStack(spacing: 5.5) {
        Image(systemName: "exclamationmark.triangle.fill")
          .font(.system(size: 11 * textScale, weight: .semibold))
          .foregroundStyle(TekmorColor.error)
        Text(summary)
          .font(.system(size: 12 * textScale, weight: .medium))
          .foregroundStyle(TekmorColor.error)
          .lineLimit(1)
          .truncationMode(.tail)
          .frame(maxWidth: maxWidth, alignment: .leading)
      }
    }
    .buttonStyle(
      TekmorFlatActionButtonStyle(
        tint: TekmorColor.error,
        active: showingErrorDetail,
        activeTint: TekmorColor.error,
        activeFill: TekmorColor.errorSubtle,
        compact: true)
    )
    .help(message)
    .popover(isPresented: $showingErrorDetail, arrowEdge: .top) {
      errorPopover(message)
    }

    if maxWidth != nil {
      button.fixedSize(horizontal: true, vertical: false)
    } else {
      button
    }
  }

  private func errorPopover(_ message: String) -> some View {
    VStack(alignment: .leading, spacing: 10) {
      HStack(spacing: 8) {
        Image(systemName: "exclamationmark.triangle.fill")
          .font(.system(size: 12.5, weight: .semibold))
          .foregroundStyle(TekmorColor.error)
        Text(l10n.tr(.init("statusBar.errorDetails", defaultValue: "Error Details")))
          .font(.system(size: 12.5, weight: .semibold))
          .foregroundStyle(TekmorColor.textInk)
        Spacer(minLength: 8)
      }

      ViewThatFits(in: .vertical) {
        errorDetailText(message)
        ScrollView {
          errorDetailText(message)
        }
      }
      .frame(maxHeight: 220)

      HStack(spacing: 6) {
        if canViewErrorLog {
          Button(l10n.tr(.init("action.viewLog", defaultValue: "View Log")), action: viewErrorLog)
            .buttonStyle(TekmorFlatActionButtonStyle(tint: TekmorColor.brand, compact: true))
        }
        Spacer(minLength: 0)
        Button(l10n.tr(.init("action.copy", defaultValue: "Copy"))) {
          workspace.copyText(
            message,
            label: l10n.tr(.init("notice.copiedError", defaultValue: "Error message copied")))
        }
        .buttonStyle(TekmorFlatActionButtonStyle(compact: true))
        Button(l10n.tr(.init("help.dismissBanner", defaultValue: "Dismiss"))) {
          showingErrorDetail = false
          workspace.errorMessage = nil
        }
        .buttonStyle(TekmorFlatActionButtonStyle(compact: true))
      }
    }
    .padding(14)
    .frame(width: 440)
  }

  private func errorDetailText(_ message: String) -> some View {
    Text(message)
      .font(.system(size: 12, design: .monospaced))
      .foregroundStyle(TekmorColor.textPrimary)
      .frame(maxWidth: .infinity, alignment: .leading)
      .textSelection(.enabled)
      .fixedSize(horizontal: false, vertical: true)
  }

  private func singleLineSummary(_ message: String) -> String {
    let lines = message.split(whereSeparator: \.isNewline)
      .map { $0.trimmingCharacters(in: .whitespaces) }
      .filter { !$0.isEmpty }
    return lines.isEmpty ? message : lines.joined(separator: " · ")
  }

  private var canViewErrorLog: Bool {
    switch workspace.errorLogDestination {
    case .tools:
      !workspace.output.toolLogLines.isEmpty
    case .build:
      !workspace.isShowingProjectArea && !workspace.output.logLines.isEmpty
    case nil:
      false
    }
  }

  private func viewErrorLog() {
    showingErrorDetail = false
    switch workspace.errorLogDestination {
    case .tools:
      workspace.showToolLog()
    case .build:
      workspace.showBuildLog()
    case nil:
      break
    }
  }

  private struct ReadinessGuidance {
    let text: String
    let help: String
    let action: (() -> Void)?
  }

  private var projectReadinessGuidance: ReadinessGuidance? {
    guard workspace.canStartAction,
      !workspace.loadingCube,
      workspace.errorMessage == nil,
      workspace.isShowingProjectArea,
      workspace.project != nil
    else {
      return nil
    }

    switch workspace.statusState {
    case .ready, .selectTarget, .loadedTargets, .toolsReady, .unavailableTools, .toolInstalled,
      .toolUpdated, .toolsUpdated, .toolRestored, .oldToolsCleaned:
      break
    default:
      return nil
    }

    if let issue = workspace.buildToolsIssue {
      return ReadinessGuidance(
        text: l10n.tr(
          .init("statusBar.guidance.installBuildTools", defaultValue: "Install Build Tools")),
        help: issue,
        action: { workspace.selectSidebarItem(.tools) }
      )
    }

    if workspace.configuration.cmake.configurePreset == nil
      && workspace.configuration.cmake.toolchainFile == nil
    {
      return ReadinessGuidance(
        text: l10n.tr(
          .init("statusBar.guidance.selectToolchain", defaultValue: "Select Toolchain File")),
        help: l10n.tr(
          .init(
            "help.guidance.selectToolchain",
            defaultValue: "Open Inspector to select a CMake toolchain file")),
        action: { workspace.showInspector = true }
      )
    }

    if workspace.targets.isEmpty {
      return ReadinessGuidance(
        text: l10n.tr(
          .init("statusBar.guidance.loadTargets", defaultValue: "Load Targets")),
        help: l10n.tr(
          .init(
            "help.guidance.loadTargets",
            defaultValue: "Configure CMake and scan executable targets for this project")),
        action: { workspace.start(.inspect) }
      )
    }
    if workspace.configuration.cmake.target == nil {
      return ReadinessGuidance(
        text: l10n.tr(
          .init("statusBar.guidance.selectTarget", defaultValue: "Select a target above")),
        help: l10n.tr(.init("help.target", defaultValue: "Firmware build target")),
        action: nil
      )
    }

    if let issue = workspace.programmerIssue {
      return ReadinessGuidance(
        text: l10n.tr(
          .init("statusBar.guidance.installProgrammer", defaultValue: "Install Programmer")),
        help: issue,
        action: { workspace.selectSidebarItem(.tools) }
      )
    }

    if let issue = workspace.flashHardwareIssue {
      let text =
        switch workspace.configuration.flash {
        case .uart where workspace.devices.isEmpty:
          l10n.tr(.init("statusBar.guidance.connectSerial", defaultValue: "Connect Serial Port"))
        case .uart:
          l10n.tr(
            .init("statusBar.guidance.selectFlashPort", defaultValue: "Select UART Flash Port"))
        case .swd where workspace.probes.isEmpty:
          l10n.tr(.init("statusBar.guidance.connectProbe", defaultValue: "Connect ST-LINK"))
        case .dfu where workspace.dfuDevices.isEmpty:
          l10n.tr(.init("statusBar.guidance.connectDFU", defaultValue: "Connect USB DFU"))
        case .swd, .dfu:
          issue
        }
      return ReadinessGuidance(
        text: text,
        help: issue,
        action: { workspace.selectSidebarItem(.devices) }
      )
    }

    return nil
  }

  @ViewBuilder
  private func readinessGuidanceControl(_ guidance: ReadinessGuidance) -> some View {
    if let action = guidance.action {
      Button(action: action) {
        HStack(spacing: 6) {
          Circle()
            .fill(TekmorColor.warning)
            .frame(width: 6, height: 6)
          Text(guidance.text)
            .font(.system(size: 12 * textScale, weight: .medium))
            .lineLimit(1)
        }
      }
      .buttonStyle(TekmorFlatActionButtonStyle(tint: TekmorColor.warning, compact: true))
      .help(guidance.help)
    } else {
      InlineStatusIndicator(
        text: guidance.text,
        color: TekmorColor.warning,
        textColor: TekmorColor.warning
      )
      .help(guidance.help)
    }
  }

  private var statusLeading: some View {
    Button {
      if workspace.isManagingTools {
        workspace.showToolLog()
      } else {
        workspace.showProjectArea()
      }
    } label: {
      InlineStatusIndicator(
        text: workspace.status,
        color: statusColor,
        textColor: workspace.running ? TekmorColor.textInk : TekmorColor.textSecondary,
        spinning: workspace.running
      )
      .contentShape(Rectangle())
    }
    .buttonStyle(.plain)
    .help(
      workspace.isManagingTools
        ? l10n.tr(.init("help.viewToolLog", defaultValue: "Show toolchain log"))
        : (workspace.isShowingProjectArea
          ? workspace.status
          : l10n.tr(.init("help.showProjectArea", defaultValue: "Show Project View"))))
  }

  private var showsBackgroundSerialIndicator: Bool {
    (workspace.serialConnected || workspace.isWaitingSerialReconnect)
      && !(workspace.canArrangeConsole && workspace.workbench.root.visiblePanes.contains(.serial))
  }

  private var hasTrailingContent: Bool {
    workspace.canUseOutputCommands || showsBackgroundSerialIndicator
  }

  @ViewBuilder
  private var trailingContent: some View {
    HStack(spacing: 10) {
      if showsBackgroundSerialIndicator {
        backgroundSerialIndicator
        if workspace.canUseOutputCommands {
          VerticalHairline(height: 12)
        }
      }
      if workspace.canUseOutputCommands {
        outputMetrics(showsSeparator: true)
        followOutput
      }
    }
  }

  @ViewBuilder
  private var narrowTrailingContent: some View {
    if workspace.canUseOutputCommands {
      ViewThatFits(in: .horizontal) {
        HStack(spacing: 8) {
          if showsBackgroundSerialIndicator {
            backgroundSerialIndicator
            VerticalHairline(height: 12)
          }
          outputMetrics()
          Spacer(minLength: 8)
          followOutput
        }
        VStack(alignment: .leading, spacing: 4) {
          if showsBackgroundSerialIndicator {
            backgroundSerialIndicator
          }
          outputMetrics()
          followOutput
        }
      }
    } else if showsBackgroundSerialIndicator {
      backgroundSerialIndicator
    }
  }

  private var backgroundSerialIndicator: some View {
    let reconnecting = workspace.isWaitingSerialReconnect && !workspace.serialConnected
    let portLabel = workspace.selectedSerial?.label ?? ""
    let summary =
      if reconnecting {
        l10n.tr(.init("action.reconnecting", defaultValue: "Reconnecting…"))
      } else {
        portLabel.isEmpty
          ? "\(workspace.configuration.serial.baud)"
          : "\(portLabel) · \(workspace.configuration.serial.baud)"
      }
    return Button(action: workspace.showSerialMonitor) {
      HStack(spacing: 5) {
        if reconnecting {
          MiniActivitySpinner(size: 9, tint: TekmorColor.warning)
        } else {
          Circle()
            .fill(TekmorColor.success)
            .frame(width: 6, height: 6)
        }
        Text(summary)
          .font(.system(size: 11.5 * textScale, weight: .medium, design: .monospaced))
          .lineLimit(1)
          .truncationMode(.middle)
          .frame(maxWidth: 220, alignment: .leading)
      }
    }
    .buttonStyle(
      TekmorFlatActionButtonStyle(
        tint: reconnecting ? TekmorColor.warning : TekmorColor.textSecondary, compact: true)
    )
    .help(
      l10n.tr(
        reconnecting
          ? .init(
            "statusBar.serialReconnectingHelp",
            defaultValue: "Waiting to reconnect. Click to open Serial Monitor.")
          : .init(
            "statusBar.serialBackgroundHelp",
            defaultValue: "Listening in background. Click to open Serial Monitor.")))
  }

  @ViewBuilder
  private func outputMetrics(showsSeparator: Bool = false) -> some View {
    let filtered = filteredSummary
    let metrics = metricSummary
    HStack(spacing: 10) {
      if let filtered {
        Text(filtered)
          .font(.system(size: 12 * textScale, design: .monospaced))
          .foregroundStyle(TekmorColor.brand)
      }

      if let metrics {
        Text(metrics)
          .font(.system(size: 12 * textScale, design: .monospaced))
          .foregroundStyle(TekmorColor.textSecondary)
      }
    }
    if showsSeparator && (filtered != nil || metrics != nil) {
      VerticalHairline(height: 12)
    }
  }

  private var followOutput: some View {
    let follow = activeFollowBinding
    let title = l10n.tr(.init("statusBar.followOutput", defaultValue: "Follow Output"))
    return Toggle(isOn: follow) {
      HStack(spacing: 4.5) {
        Image(systemName: "arrow.down.to.line")
          .font(.system(size: 10.5 * textScale, weight: .semibold))
        Text(title)
      }
    }
    .toggleStyle(.button)
    .tint(TekmorColor.brand)
    .buttonStyle(
      TekmorFlatActionButtonStyle(
        tint: TekmorColor.textTertiary,
        active: follow.wrappedValue,
        compact: true)
    )
    .help(title)
    .fixedSize()
  }

  private var statusColor: Color {
    switch workspace.statusState {
    case .failed: TekmorColor.error
    case .buildComplete, .verifiedNeedsReset, .verifiedAndReset, .verifiedAndStarted,
      .targetReset, .flashErased, .flashDumped, .projectCacheCleared, .toolsReady, .toolInstalled,
      .toolUpdated, .toolsUpdated, .toolRestored, .oldToolsCleaned:
      TekmorColor.success
    default: TekmorColor.brandBright
    }
  }

  private var filteredSummary: String? {
    switch workspace.activePane {
    case .buildLog:
      guard workspace.output.logOnlyIssues else { return nil }
      return l10n.tr(
        .init(
          "statusBar.filter.showing",
          defaultValue:
            "Showing \(workspace.output.filteredLogLines.count)/\(workspace.output.logLines.count)")
      )
    case .serial:
      guard workspace.output.isSerialFiltering else { return nil }
      let shown = workspace.output.filteredSerialLines(
        includeTimestamps: workspace.showTimestamps
      ).count
      return l10n.tr(
        .init(
          "statusBar.filter.showing",
          defaultValue: "Showing \(shown)/\(workspace.output.serialLines.count)"))
    case .terminal:
      return nil
    }
  }

  private var metricSummary: String? {
    switch workspace.activePane {
    case .buildLog:
      return
        "\(l10n.tr(.init("count.lines", defaultValue: "\(workspace.output.logLines.count) lines"))) · \(workspace.formatBytes(workspace.output.log.utf8.count))"
    case .serial:
      let rx =
        "RX \(l10n.tr(.init("count.lines", defaultValue: "\(workspace.output.serialLineCount) lines"))) · \(workspace.formatBytes(workspace.output.serialByteCount))"
      if workspace.output.serialTXByteCount > 0 {
        return "\(rx) · TX \(workspace.formatBytes(workspace.output.serialTXByteCount))"
      }
      return rx
    case .terminal:
      return nil
    }
  }

  private var activeFollowBinding: Binding<Bool> {
    workspace.activePane == .serial ? $workspace.followSerial : $workspace.followBuildLog
  }
}
