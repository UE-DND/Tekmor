import SwiftUI
import TekmorCore

/// Read-only sheet presenting parsed STM32 Option Bytes and Read Out Protection (RDP) status.
struct OptionBytesSheet: View {
  let workspace: Workspace
  let session: Workspace.OptionBytesSession
  @Environment(\.l10n) private var l10n

  private var activeSession: Workspace.OptionBytesSession {
    workspace.optionBytesSession ?? session
  }

  var body: some View {
    let current = activeSession
    VStack(alignment: .leading, spacing: 14) {
      header(for: current)

      HairlineDivider()

      content(for: current)
        .frame(maxWidth: .infinity, minHeight: 220, maxHeight: 340, alignment: .topLeading)

      HairlineDivider()

      footer(for: current)
    }
    .padding(20)
    .frame(width: 520)
  }

  private func header(for current: Workspace.OptionBytesSession) -> some View {
    VStack(alignment: .leading, spacing: 4) {
      Text(l10n.tr(.init("optionBytes.title", defaultValue: "Option Bytes")))
        .font(.headline)
      Text(workspace.targetLabel(current.connection))
        .font(.system(size: 12, design: .monospaced))
        .foregroundStyle(TekmorColor.textSecondary)
        .lineLimit(1)
        .truncationMode(.middle)
    }
  }

  @ViewBuilder
  private func content(for current: Workspace.OptionBytesSession) -> some View {
    if current.loading {
      VStack(spacing: 10) {
        ProgressView()
          .controlSize(.small)
        Text(
          l10n.tr(.init("optionBytes.reading", defaultValue: "Reading target Option Bytes…"))
        )
        .font(.system(size: 12.5))
        .foregroundStyle(TekmorColor.textSecondary)
      }
      .frame(maxWidth: .infinity, maxHeight: .infinity)
    } else if case .failure(let error) = current.result {
      VStack(alignment: .leading, spacing: 10) {
        FlatCalloutStrip(
          icon: "exclamationmark.triangle.fill",
          message: error.localizedDescription,
          accent: TekmorColor.error,
          background: TekmorColor.errorSubtle
        )
        Spacer()
      }
    } else if case .success(let info) = current.result {
      VStack(alignment: .leading, spacing: 12) {
        rdpCallout(for: info)

        if info.entries.isEmpty {
          ScrollView {
            Text(
              info.rawOutput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                ? l10n.tr(
                  .init(
                    "optionBytes.empty",
                    defaultValue: "No Option Bytes fields were returned by STM32CubeProgrammer."))
                : info.rawOutput
            )
            .font(.system(size: 11.5, design: .monospaced))
            .foregroundStyle(TekmorColor.textPrimary)
            .textSelection(.enabled)
            .frame(maxWidth: .infinity, alignment: .leading)
          }
        } else {
          ScrollView {
            LazyVStack(alignment: .leading, spacing: 0) {
              ForEach(Array(info.entries.enumerated()), id: \.element.id) { index, entry in
                optionByteRow(entry)
                if index < info.entries.count - 1 {
                  HairlineDivider()
                }
              }
            }
          }
        }
      }
    } else {
      EmptyView()
    }
  }

  private func rdpCallout(for info: OptionBytesInfo) -> some View {
    let (icon, title, accent, background): (String, String, Color, Color) =
      switch info.rdpLevel {
      case .level0:
        (
          "lock.open.fill",
          l10n.tr(
            .init(
              "optionBytes.rdp.level0",
              defaultValue: "RDP Level 0 (\(info.rdpValue ?? "0xAA")) — No read protection")),
          TekmorColor.success,
          TekmorColor.successSubtle
        )
      case .levelHalf:
        (
          "lock.shield.fill",
          l10n.tr(
            .init(
              "optionBytes.rdp.levelHalf",
              defaultValue:
                "RDP Level 0.5 (\(info.rdpValue ?? "0x55")) — Debug access is limited to the non-secure domain"
            )),
          TekmorColor.warning,
          TekmorColor.warningSubtle
        )
      case .level1:
        (
          "lock.fill",
          l10n.tr(
            .init(
              "optionBytes.rdp.level1",
              defaultValue:
                "RDP Level 1 (\(info.rdpValue ?? "0xBB")) — Flash read and programming are locked until protection is cleared"
            )),
          TekmorColor.warning,
          TekmorColor.warningSubtle
        )
      case .level2:
        (
          "lock.slash.fill",
          l10n.tr(
            .init(
              "optionBytes.rdp.level2",
              defaultValue:
                "RDP Level 2 (\(info.rdpValue ?? "0xCC")) — Chip is permanently locked")),
          TekmorColor.error,
          TekmorColor.errorSubtle
        )
      case .unknown:
        (
          "info.circle.fill",
          l10n.tr(
            .init(
              "optionBytes.rdp.unknown",
              defaultValue: "Read Out Protection (RDP) status unavailable")),
          TekmorColor.brand,
          TekmorColor.brandTintSubtle
        )
      }

    return FlatCalloutStrip(
      icon: icon,
      message: title,
      accent: accent,
      background: background
    )
  }

  private func optionByteRow(_ entry: OptionByteEntry) -> some View {
    HStack(alignment: .firstTextBaseline, spacing: 12) {
      Text(entry.name)
        .font(.system(size: 12, weight: .semibold, design: .monospaced))
        .foregroundStyle(TekmorColor.textInk)
        .frame(width: 140, alignment: .leading)
        .textSelection(.enabled)

      Text(entry.value)
        .font(.system(size: 12, design: .monospaced))
        .foregroundStyle(TekmorColor.brand)
        .frame(width: 84, alignment: .leading)
        .textSelection(.enabled)

      if let description = entry.description {
        Text(description)
          .font(.system(size: 11.5))
          .foregroundStyle(TekmorColor.textSecondary)
          .frame(maxWidth: .infinity, alignment: .leading)
          .textSelection(.enabled)
      } else {
        Spacer(minLength: 0)
      }
    }
    .padding(.vertical, 6)
    .padding(.horizontal, 4)
  }

  private func footer(for current: Workspace.OptionBytesSession) -> some View {
    HStack(spacing: 8) {
      if case .success(let info) = current.result {
        Button(l10n.tr(.init("optionBytes.copyRaw", defaultValue: "Copy Raw Output"))) {
          workspace.copyText(
            info.rawOutput,
            label: l10n.tr(.init("notice.copiedOptionBytes", defaultValue: "Option Bytes copied")))
        }
      }
      Spacer()
      Button(l10n.tr(.init("action.refresh", defaultValue: "Refresh"))) {
        workspace.reloadOptionBytes()
      }
      .disabled(current.loading || workspace.programmerIssue != nil)
      Button(l10n.tr(.init("action.done", defaultValue: "Done"))) {
        workspace.optionBytesSession = nil
      }
      .keyboardShortcut(.defaultAction)
    }
  }
}
