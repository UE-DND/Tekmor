import SwiftUI
import TekmorWorkbench

/// Pure flat terminal & build-log viewport without redundant footer chrome.
/// Follow state & metrics are coordinated directly with `Workspace` and the unified bottom `StatusBarView`.
struct ConsoleViewport: View {
  enum Mode {
    case buildLog
    case serial
  }

  let mode: Mode
  let lines: [ConsoleBuffer.Line]
  let totalLineCount: Int
  let searchResults: ConsoleSearchResults
  let currentMatch: ConsoleSearchResults.Match?
  var fontSize: CGFloat = 12.5
  @Binding var follow: Bool
  var onlyIssues: Bool = false
  var isFilteringLines: Bool = false
  var onClearFilter: (() -> Void)? = nil
  var showTimestamps: Bool = true
  var emptyIcon: String
  var emptyTitle: String
  var emptySubtitle: String
  var emptyActionTitle: String? = nil
  var emptyAction: (() -> Void)? = nil
  var emptySecondaryActionTitle: String? = nil
  var emptySecondaryAction: (() -> Void)? = nil
  var onCopyAll: () -> Void
  var onCopyLine: (String) -> Void
  var onResolveLocation: ((String) -> BuildDiagnosticLocation?)? = nil
  var onOpenLocation: ((BuildDiagnosticLocation) -> Void)? = nil
  var onRevealLocation: ((BuildDiagnosticLocation) -> Void)? = nil
  @Environment(\.l10n) private var l10n

  var body: some View {
    contentArea
      .background(TekmorColor.workspaceBackground)
  }

  @ViewBuilder
  private var contentArea: some View {
    if lines.isEmpty {
      let isFilteringIssues = onlyIssues && totalLineCount > 0
      let isFilteringSearch = isFilteringLines && totalLineCount > 0
      ContentUnavailableView {
        if isFilteringIssues {
          Label(
            l10n.tr(.init("console.noIssues", defaultValue: "No Warnings or Errors")),
            systemImage: "checkmark.circle")
        } else if isFilteringSearch {
          Label(
            l10n.tr(.init("console.noMatchingLines", defaultValue: "No Matching Lines")),
            systemImage: "line.3.horizontal.decrease.circle")
        } else {
          Label(emptyTitle, systemImage: emptyIcon)
        }
      } description: {
        if !isFilteringIssues && !isFilteringSearch && !emptySubtitle.isEmpty {
          Text(emptySubtitle)
        }
      } actions: {
        if isFilteringSearch, let onClearFilter {
          Button(
            l10n.tr(.init("console.clearFilter", defaultValue: "Show All Lines")),
            action: onClearFilter
          )
          .buttonStyle(.bordered)
          .controlSize(.small)
        } else if !isFilteringIssues && !isFilteringSearch, let emptyActionTitle, let emptyAction {
          let actions = Group {
            Button(emptyActionTitle, action: emptyAction)
              .buttonStyle(.bordered)
              .controlSize(.small)
            if let emptySecondaryActionTitle, let emptySecondaryAction {
              Button(emptySecondaryActionTitle, action: emptySecondaryAction)
                .buttonStyle(
                  TekmorFlatActionButtonStyle(tint: TekmorColor.textSecondary, compact: true))
            }
          }
          ViewThatFits(in: .horizontal) {
            HStack(spacing: 8) { actions }
              .fixedSize(horizontal: true, vertical: false)
            VStack(spacing: 8) { actions }
          }
        }
      }
      .frame(maxWidth: .infinity, maxHeight: .infinity)
    } else {
      let matchesByLine = Dictionary(grouping: searchResults.matches, by: \.lineID)
      ConsoleScrollView(
        lines: lines,
        matchesByLine: matchesByLine,
        hasActiveSearch: !searchResults.query.isEmpty,
        searchQuery: searchResults.query,
        currentMatch: currentMatch,
        follow: $follow,
        jumpToLatestLabel: l10n.tr(.init("console.jumpToLatest", defaultValue: "Jump to Latest"))
      ) { line, matches in
        consoleRow(line, matches: matches)
      }
    }
  }

  private struct FindScrollTrigger: Equatable {
    let query: String
    let match: ConsoleSearchResults.Match?
  }

  private struct ConsoleScrollView<Row: View>: View {
    let lines: [ConsoleBuffer.Line]
    let matchesByLine: [Int: [ConsoleSearchResults.Match]]
    let hasActiveSearch: Bool
    let searchQuery: String
    let currentMatch: ConsoleSearchResults.Match?
    @Binding var follow: Bool
    let jumpToLatestLabel: String
    @ViewBuilder let rowContent: (ConsoleBuffer.Line, [ConsoleSearchResults.Match]) -> Row
    @State private var isManuallyScrolling = false

    private struct ScrollTrigger: Equatable {
      let lastID: Int?
      let lastLength: Int
      let follow: Bool
      let isManuallyScrolling: Bool
      let hasActiveSearch: Bool
    }

    private var scrollTrigger: ScrollTrigger {
      ScrollTrigger(
        lastID: lines.last?.id,
        lastLength: lines.last?.text.count ?? 0,
        follow: follow,
        isManuallyScrolling: isManuallyScrolling,
        hasActiveSearch: hasActiveSearch
      )
    }

    var body: some View {
      ScrollViewReader { proxy in
        ZStack(alignment: .bottomTrailing) {
          ScrollView(.vertical) {
            LazyVStack(alignment: .leading, spacing: 1) {
              ForEach(lines) { line in
                rowContent(line, matchesByLine[line.id] ?? [])
                  .id(line.id)
              }
            }
            .padding(.vertical, 8)
            .padding(.horizontal, 10)
            .frame(maxWidth: .infinity, alignment: .leading)
          }
          .defaultScrollAnchor(
            follow && !isManuallyScrolling && !hasActiveSearch ? .bottom : nil, for: .sizeChanges
          )
          .onScrollPhaseChange { _, phase in
            isManuallyScrolling = phase.isScrolling && phase != .animating
          }
          .onDisappear { isManuallyScrolling = false }
          .onScrollGeometryChange(for: ConsoleAutoFollow.Metrics.self) { geometry in
            ConsoleAutoFollow.Metrics(
              offsetY: geometry.visibleRect.minY,
              visibleHeight: geometry.visibleRect.height,
              contentHeight: geometry.contentSize.height
            )
          } action: { previous, current in
            if let next = ConsoleAutoFollow.nextFollowState(
              from: previous,
              to: current,
              isFollowing: follow,
              hasActiveSearch: hasActiveSearch
            ) {
              follow = next
            }
          }
          .task(id: scrollTrigger) {
            guard follow, !isManuallyScrolling, !hasActiveSearch, let lastID = lines.last?.id
            else { return }
            // Run after the current layout pass so NSScrollView never hits layout recursion,
            // while remaining shorter than Workspace's batch window so continuous logs never starve.
            try? await Task.sleep(for: .milliseconds(10))
            guard !Task.isCancelled, !isManuallyScrolling else { return }
            proxy.scrollTo(lastID, anchor: .bottom)
          }
          .task(id: FindScrollTrigger(query: searchQuery, match: currentMatch)) {
            guard let currentMatch else { return }
            follow = false
            try? await Task.sleep(for: .milliseconds(10))
            guard !Task.isCancelled else { return }
            proxy.scrollTo(currentMatch.lineID, anchor: .center)
          }

          if !follow {
            Button {
              follow = true
            } label: {
              Label(jumpToLatestLabel, systemImage: "arrow.down.to.line")
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(Color.white)
                .padding(.horizontal, 10)
                .padding(.vertical, 5)
                .background(TekmorColor.ctaBottom, in: Capsule())
            }
            .buttonStyle(.plain)
            .padding(12)
          }
        }
      }
    }
  }

  private func consoleRow(
    _ line: ConsoleBuffer.Line, matches: [ConsoleSearchResults.Match]
  ) -> some View {
    let rowBackground: Color =
      switch line.kind {
      case .error: TekmorColor.errorSubtle
      case .warning: TekmorColor.warningSubtle
      case .success: TekmorColor.successSubtle
      case .tx: TekmorColor.brandTintSubtle
      default: .clear
      }

    let textColor: Color =
      switch line.kind {
      case .error: TekmorColor.error
      case .warning: TekmorColor.warning
      case .success: TekmorColor.success
      case .info: TekmorColor.brandBright
      case .command: TekmorColor.primaryTonal
      case .tx: TekmorColor.signalCyan
      case .normal: TekmorColor.textPrimary
      }

    let location: BuildDiagnosticLocation? =
      mode == .buildLog ? onResolveLocation?(line.text) : nil

    return HStack(alignment: .firstTextBaseline, spacing: 10) {
      if let severity = severityLabel(for: line.kind) {
        Label(severity.title, systemImage: severity.symbol)
          .labelStyle(.iconOnly)
          .font(.system(size: max(11, fontSize - 1), weight: .medium))
          .foregroundStyle(textColor)
      }
      if mode == .serial, showTimestamps, let timestamp = line.timestamp {
        ConsoleHighlightedText(
          text: timestamp, matches: matches.filter { $0.field == .timestamp },
          currentMatch: currentMatch
        )
        .font(.system(size: max(10, fontSize - 1), weight: .regular, design: .monospaced))
        .foregroundStyle(TekmorColor.textTertiary)
        .fixedSize()
      }
      ConsoleHighlightedText(
        text: line.text.isEmpty ? " " : line.text, matches: matches.filter { $0.field == .text },
        currentMatch: currentMatch, styleRuns: line.styleRuns
      )
      .font(
        .system(
          size: fontSize, weight: line.kind == .error ? .medium : .regular, design: .monospaced)
      )
      .foregroundStyle(textColor)
      .textSelection(.enabled)
      .frame(maxWidth: .infinity, alignment: .leading)
      if let location, let onOpenLocation {
        Button {
          onOpenLocation(location)
        } label: {
          HStack(spacing: 3) {
            Text(location.displayLabel)
              .font(.system(size: max(10.5, fontSize - 1.5), weight: .medium, design: .monospaced))
            Image(systemName: "arrow.up.forward")
              .font(.system(size: max(9, fontSize - 3), weight: .semibold))
          }
        }
        .buttonStyle(TekmorFlatActionButtonStyle(tint: textColor, compact: true))
        .fixedSize()
        .help(
          l10n.tr(
            .init(
              "help.openSourceLocation",
              defaultValue: "Open \(location.displayLabel) in editor")))
      }
    }
    .padding(.horizontal, 6)
    .padding(.vertical, 1.5)
    .background(rowBackground, in: RoundedRectangle(cornerRadius: 3, style: .continuous))
    .contextMenu {
      if let location {
        if let onOpenLocation {
          Button(
            l10n.tr(
              .init("console.openSourceLocation", defaultValue: "Open \(location.displayLabel)"))
          ) {
            onOpenLocation(location)
          }
        }
        if let onRevealLocation {
          Button(
            l10n.tr(
              .init("console.revealSourceFile", defaultValue: "Reveal Source File in Finder"))
          ) {
            onRevealLocation(location)
          }
        }
        Divider()
      }
      Button(l10n.tr(.init("console.copyLine", defaultValue: "Copy Line"))) {
        onCopyLine(line.text)
      }
      Button(l10n.tr(.init("console.copyAll", defaultValue: "Copy All Output")), action: onCopyAll)
    }
  }

  private func severityLabel(for kind: ConsoleBuffer.Line.Kind) -> (title: String, symbol: String)?
  {
    switch kind {
    case .error:
      (l10n.tr(.init("console.line.error", defaultValue: "Error")), "xmark.circle.fill")
    case .warning:
      (l10n.tr(.init("console.line.warning", defaultValue: "Warning")), "exclamationmark.triangle")
    case .success:
      (l10n.tr(.init("console.line.success", defaultValue: "Success")), "checkmark.circle")
    case .tx:
      (l10n.tr(.init("console.line.tx", defaultValue: "Sent")), "arrow.up.right")
    default:
      nil
    }
  }
}
