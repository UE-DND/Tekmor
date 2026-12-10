import SwiftUI
import TekmorCore

/// Flat native macOS view for global STM32CubeCLI and its managed bundles.
struct ToolchainsView: View {
  @Bindable var workspace: Workspace
  @State private var bundlesExpanded = true
  @Environment(\.l10n) private var l10n

  private var managedBundles: [CubeBundle] {
    workspace.buildBundleRows + workspace.programmerBundleRows
  }

  var body: some View {
    ScrollView {
      VStack(alignment: .leading, spacing: 24) {
        cubeSection
        bundlesSection
      }
      .padding(.horizontal, 24)
      .padding(.vertical, 20)
      .frame(maxWidth: .infinity, alignment: .leading)
    }
    .background(TekmorColor.workspaceBackground)
  }

  // MARK: - STM32CubeCLI Core

  private var cubeSection: some View {
    let installed = workspace.cubeVersion != nil
    let installing = workspace.isInstallingCube
    let checking = workspace.loadingCube && !installing
    let status: ToolRowStatus =
      if installing {
        .spinning(l10n.tr(.init("tools.status.installing", defaultValue: "Installing…")))
      } else if checking {
        .spinning(l10n.tr(.init("tools.status.checking", defaultValue: "Checking…")))
      } else if installed {
        .installed(l10n.tr(.init("tools.status.installed", defaultValue: "Installed")))
      } else {
        .pending(l10n.tr(.init("tools.status.pending", defaultValue: "Not Installed")))
      }

    return VStack(alignment: .leading, spacing: 0) {
      sectionHeader(title: "STM32CubeCLI")

      HairlineDivider()

      if case .custom(let message) = workspace.cubeMessageState {
        FlatCalloutStrip(
          icon: "exclamationmark.triangle.fill",
          message: message,
          accent: TekmorColor.warning,
          background: TekmorColor.warningSubtle
        )
        HairlineDivider()
      }

      FlatToolRow(
        icon: "terminal",
        iconColor: installing || checking
          ? TekmorColor.brand : (installed ? TekmorColor.success : TekmorColor.textTertiary),
        title: "STM32CubeCLI",
        version: workspace.cubeDisplayVersion.map(ToolRowVersion.current),
        status: status
      ) {
        if installed {
          Button {
            workspace.revealInFinder(URL(filePath: workspace.cubeExecutablePath))
          } label: {
            Image(systemName: "folder")
          }
          .buttonStyle(TekmorIconButtonStyle())
          .accessibilityLabel(
            l10n.tr(.init("action.revealInFinder", defaultValue: "Reveal in Finder"))
          )
          .help(l10n.tr(.init("action.revealInFinder", defaultValue: "Reveal in Finder")))
        } else {
          Button(l10n.tr(.init("tools.action.install", defaultValue: "Install"))) {
            workspace.start(.installCube)
          }
          .buttonStyle(.borderedProminent)
          .tint(TekmorColor.ctaBottom)
          .controlSize(.small)
          .disabled(!workspace.canStartAction || workspace.loadingCube)
        }
      }
    }
  }

  // MARK: - CubeCLI Managed Bundles

  private var bundlesSection: some View {
    let bundles = managedBundles
    let installedCount = bundles.filter(\.installed).count
    let hasMissing = workspace.missingRequiredToolCount > 0
    let issue = workspace.toolchainValidationIssue
    let canRepair = workspace.cubeVersion != nil && !hasMissing && issue != nil
    let canShowUpdateStatus = workspace.cubeVersion != nil && !hasMissing && issue == nil
    let updates = workspace.updatableTargets
    let obsoleteBundles = workspace.obsoleteBundles

    return VStack(alignment: .leading, spacing: 0) {
      HStack(spacing: 6) {
        Button {
          bundlesExpanded.toggle()
        } label: {
          HStack(spacing: 5) {
            Text(l10n.tr(.init("tools.section.bundles", defaultValue: "Managed Components")))
              .font(.system(size: 12, weight: .semibold))
              .foregroundStyle(TekmorColor.textSecondary)
            if workspace.hasCheckedCube {
              Text("\(installedCount)/\(bundles.count)")
                .font(.system(size: 11, weight: .medium, design: .monospaced))
                .foregroundStyle(TekmorColor.textTertiary)
            }
            Image(systemName: bundlesExpanded ? "chevron.down" : "chevron.right")
              .font(.system(size: 9.5, weight: .semibold))
              .foregroundStyle(TekmorColor.textTertiary)
              .accessibilityHidden(true)
          }
          .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityValue(
          l10n.tr(
            bundlesExpanded
              ? .init("tools.bundles.expanded", defaultValue: "Expanded")
              : .init("tools.bundles.collapsed", defaultValue: "Collapsed")))

        Spacer()

        if canRepair {
          Button(l10n.tr(.init("tools.action.repair", defaultValue: "Repair"))) {
            workspace.start(.prepareAllTools)
          }
          .buttonStyle(TekmorFlatActionButtonStyle(tint: TekmorColor.brand, compact: true))
          .disabled(!workspace.canStartAction || workspace.loadingCube)
        } else if canShowUpdateStatus {
          if case .updatingToolProgress = workspace.statusState {
            InlineStatusIndicator(
              text: workspace.status,
              color: TekmorColor.brand,
              textColor: TekmorColor.textSecondary,
              spinning: true)
          } else if workspace.checkingToolUpdates {
            InlineStatusIndicator(
              text: l10n.tr(
                .init("tools.status.checkingUpdates", defaultValue: "Checking for Updates…")),
              color: TekmorColor.brand,
              textColor: TekmorColor.textSecondary,
              spinning: true)
          } else if !updates.isEmpty {
            let countText = l10n.tr(
              .init("sidebar.tools.updateCount", defaultValue: "\(updates.count) updates"))
            let totalBytes = updates.compactMap(\.packedSize).reduce(Int64(0), +)
            let summary =
              totalBytes > 0
              ? "\(countText) · \(workspace.formatBytes64(totalBytes))"
              : countText
            Text(summary)
              .font(.system(size: 11.5).monospacedDigit())
              .foregroundStyle(TekmorColor.textSecondary)
              .lineLimit(1)
          } else if workspace.hasCheckedToolUpdates && workspace.toolUpdateCheckError == nil {
            InlineStatusIndicator(
              text: l10n.tr(.init("tools.status.upToDate", defaultValue: "Up to date")),
              color: TekmorColor.success,
              textColor: TekmorColor.textSecondary,
              icon: "checkmark.circle.fill")
          }
        }
      }
      .frame(minHeight: 22)
      .padding(.bottom, 6)

      HairlineDivider()

      if let issue {
        FlatCalloutStrip(
          icon: "exclamationmark.triangle.fill",
          message: issue,
          accent: TekmorColor.warning,
          background: TekmorColor.warningSubtle
        )
        HairlineDivider()
      } else if let updateError = workspace.toolUpdateCheckError {
        FlatCalloutStrip(
          icon: "exclamationmark.triangle.fill",
          message: updateError,
          accent: TekmorColor.warning,
          background: TekmorColor.warningSubtle
        ) {
          Button(l10n.tr(.init("action.retry", defaultValue: "Retry"))) {
            Task { await workspace.checkToolUpdates() }
          }
          .buttonStyle(TekmorFlatActionButtonStyle(tint: TekmorColor.brand, compact: true))
          .disabled(
            !workspace.canStartAction || workspace.loadingCube || workspace.checkingToolUpdates)
        }
        HairlineDivider()
      }

      if !obsoleteBundles.isEmpty {
        FlatCalloutStrip(
          icon: "trash",
          message: l10n.tr(
            .init(
              "tools.obsolete.message",
              defaultValue: "\(obsoleteBundles.count) old component versions can be removed."
            )),
          accent: TekmorColor.brand,
          background: TekmorColor.brandTintSubtle
        ) {
          Button(
            l10n.tr(
              .init("tools.action.reviewOldVersions", defaultValue: "Remove Old Versions…"))
          ) {
            workspace.requestObsoleteBundleCleanup(obsoleteBundles)
          }
          .buttonStyle(TekmorFlatActionButtonStyle(tint: TekmorColor.brand, compact: true))
          .disabled(!workspace.canStartAction || workspace.loadingCube)
        }
        HairlineDivider()
      }

      if bundlesExpanded {
        ForEach(Array(bundles.enumerated()), id: \.element.id) { index, bundle in
          bundleRow(bundle)
          if index < bundles.count - 1 {
            HairlineDivider().padding(.leading, 38)
          }
        }
      }
    }
  }

  // MARK: - Bundle Row

  private func bundleRow(_ bundle: CubeBundle) -> some View {
    let name = workspace.toolName(bundle.name)
    let installing = workspace.isInstallingBundle(bundle)
    let updating = workspace.isUpdatingBundle(bundle)
    let restoring = workspace.toolActivity == .restoringBundle(bundle.name)
    let update = workspace.availableUpdate(for: bundle)
    let previous = workspace.previousBundles.first { $0.name == bundle.name }
    let checkingInitial = workspace.loadingCube && !workspace.hasCheckedCube
    let status: ToolRowStatus =
      if updating {
        .spinning(l10n.tr(.init("tools.status.updating", defaultValue: "Updating…")))
      } else if restoring {
        .spinning(l10n.tr(.init("tools.status.restoring", defaultValue: "Restoring…")))
      } else if installing {
        .spinning(l10n.tr(.init("tools.status.installing", defaultValue: "Installing…")))
      } else if checkingInitial {
        .spinning(l10n.tr(.init("tools.status.checking", defaultValue: "Checking…")))
      } else if bundle.installed {
        .installed(l10n.tr(.init("tools.status.installed", defaultValue: "Installed")))
      } else {
        .pending(l10n.tr(.init("tools.status.pending", defaultValue: "Not Installed")))
      }

    let iconColor: Color =
      if updating || restoring || installing || checkingInitial {
        TekmorColor.brand
      } else if bundle.installed {
        TekmorColor.success
      } else {
        TekmorColor.textTertiary
      }

    let displayVersion: ToolRowVersion? =
      if bundle.installed && !bundle.version.isEmpty {
        if let update {
          .update(
            current: bundle.version,
            next: update.version,
            size: update.packedSize.map(workspace.formatBytes64))
        } else {
          .current(bundle.version)
        }
      } else {
        nil
      }

    return FlatToolRow(
      icon: bundleIcon(bundle.name),
      iconColor: iconColor,
      title: name,
      version: displayVersion,
      status: status
    ) {
      HStack(spacing: 8) {
        if bundle.installed {
          if let update {
            Button(l10n.tr(.init("tools.action.update", defaultValue: "Update"))) {
              workspace.requestToolUpdates([update])
            }
            .buttonStyle(.bordered)
            .controlSize(.small)
            .accessibilityLabel(
              l10n.tr(
                .init(
                  "tools.accessibility.updateVersion",
                  defaultValue: "Update \(name) to \(update.version)"))
            )
            .disabled(!workspace.canStartAction || workspace.loadingCube)
          }
          if let previous {
            let description = l10n.tr(
              .init(
                "tools.accessibility.restoreVersion",
                defaultValue: "Restore \(name) \(previous.version)"))
            Button(l10n.tr(.init("tools.restore.reviewAction", defaultValue: "Restore…"))) {
              workspace.requestRestoreBundle(previous, replacing: bundle)
            }
            .buttonStyle(.bordered)
            .controlSize(.small)
            .accessibilityLabel(description)
            .help(description)
            .disabled(!workspace.canStartAction || workspace.loadingCube)
          }
          if let path = bundle.path {
            Button {
              workspace.revealInFinder(path)
            } label: {
              Image(systemName: "folder")
            }
            .buttonStyle(TekmorIconButtonStyle())
            .accessibilityLabel(
              l10n.tr(.init("action.revealInFinder", defaultValue: "Reveal in Finder"))
            )
            .help(l10n.tr(.init("action.revealInFinder", defaultValue: "Reveal in Finder")))
          }
        } else {
          Button(l10n.tr(.init("tools.action.install", defaultValue: "Install"))) {
            workspace.start(.installBundle(bundle.name))
          }
          .buttonStyle(.bordered)
          .controlSize(.small)
          .disabled(
            !workspace.canStartAction || workspace.loadingCube || workspace.cubeVersion == nil
          )
          .help(
            workspace.cubeVersion == nil
              ? l10n.tr(
                .init("tools.help.requiresCubeCLI", defaultValue: "Install STM32CubeCLI first"))
              : l10n.tr(.init("tools.action.install", defaultValue: "Install")))
        }
      }
    }
  }

  private func bundleIcon(_ name: String) -> String {
    switch name {
    case "cmake": "hammer"
    case "gnu-tools-for-stm32": "cpu"
    case "ninja": "bolt"
    case CubeCLI.programmerBundleName: "memorychip"
    default: "shippingbox"
    }
  }

  private func sectionHeader(title: String) -> some View {
    HStack(spacing: 6) {
      Text(title)
        .font(.system(size: 12, weight: .semibold))
        .foregroundStyle(TekmorColor.textSecondary)
      Spacer()
    }
    .frame(minHeight: 22)
    .padding(.bottom, 6)
  }
}

private enum ToolRowVersion {
  case current(String)
  case update(current: String, next: String, size: String?)
}

private enum ToolRowStatus {
  case installed(String)
  case pending(String)
  case spinning(String)

  var accessibilityText: String {
    switch self {
    case .installed(let text), .pending(let text), .spinning(let text):
      text
    }
  }
}

private struct FlatToolRow<Trailing: View>: View {
  let icon: String
  let iconColor: Color
  let title: String
  let version: ToolRowVersion?
  let status: ToolRowStatus?
  @ViewBuilder let trailing: () -> Trailing
  @Environment(\.l10n) private var l10n
  @State private var hovered = false

  var body: some View {
    HStack(spacing: 12) {
      Image(systemName: icon)
        .font(.system(size: 14, weight: .medium))
        .foregroundStyle(iconColor)
        .frame(width: 20, alignment: .center)
        .accessibilityLabel(status?.accessibilityText ?? "")

      VStack(alignment: .leading, spacing: 3) {
        Text(title)
          .font(.system(size: 13, weight: .semibold))
          .foregroundStyle(TekmorColor.textInk)
          .lineLimit(1)

        if let version {
          versionBadge(for: version)
        }
      }

      Spacer(minLength: 10)

      HStack(spacing: 12) {
        if let status {
          statusIndicator(for: status)
        }
        trailing()
      }
      .fixedSize(horizontal: true, vertical: false)
    }
    .padding(.horizontal, 6)
    .padding(.vertical, 11)
    .background(
      hovered ? TekmorColor.hoverFill : .clear,
      in: RoundedRectangle(cornerRadius: TekmorRadius.control, style: .continuous)
    )
    .onHover { hovered = $0 }
  }

  @ViewBuilder
  private func versionBadge(for version: ToolRowVersion) -> some View {
    switch version {
    case .current(let value):
      Text(value)
        .font(.system(size: 11.5, design: .monospaced))
        .foregroundStyle(TekmorColor.textSecondary)
        .lineLimit(1)
        .help(value)
    case .update(let current, let next, let size):
      let summary =
        if let size {
          l10n.tr(
            .init(
              "tools.bundle.updateVersionWithSize", defaultValue: "\(current) → \(next) (\(size))"))
        } else {
          l10n.tr(.init("tools.bundle.updateVersion", defaultValue: "\(current) → \(next)"))
        }
      HStack(spacing: 5) {
        Text(current)
          .foregroundStyle(TekmorColor.textTertiary)
        Image(systemName: "arrow.right")
          .font(.system(size: 9, weight: .semibold))
          .foregroundStyle(TekmorColor.textMuted)
          .accessibilityHidden(true)
        Text(next)
          .fontWeight(.medium)
          .foregroundStyle(TekmorColor.textPrimary)
        if let size {
          Text("·")
            .foregroundStyle(TekmorColor.textMuted)
          Text(size)
            .foregroundStyle(TekmorColor.textMuted)
        }
      }
      .font(.system(size: 11.5, design: .monospaced))
      .lineLimit(1)
      .help(summary)
      .accessibilityElement(children: .ignore)
      .accessibilityLabel(summary)
    }
  }

  @ViewBuilder
  private func statusIndicator(for status: ToolRowStatus) -> some View {
    switch status {
    case .installed:
      EmptyView()
    case .pending(let text):
      InlineStatusIndicator(
        text: text, color: TekmorColor.textTertiary, textColor: TekmorColor.textTertiary)
    case .spinning(let text):
      InlineStatusIndicator(
        text: text, color: TekmorColor.brand, textColor: TekmorColor.brand, spinning: true)
    }
  }
}
