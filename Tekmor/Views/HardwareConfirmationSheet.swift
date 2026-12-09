import SwiftUI
import TekmorCore

struct HardwareConfirmationSheet: View {
  private struct ReadTaskID: Equatable {
    let connection: ChipConnection?
    let attempt: Int
  }

  let workspace: Workspace
  let confirmation: Workspace.HardwareConfirmation
  @State private var address = ""
  @State private var readAttempt = 0
  @Environment(\.l10n) private var l10n

  private var trimmedAddress: String {
    address.trimmingCharacters(in: .whitespacesAndNewlines)
  }

  private var value: UInt64? {
    let input = trimmedAddress.lowercased()
    let digits = input.hasPrefix("0x") ? input.dropFirst(2) : input[...]
    guard !digits.isEmpty, digits.count <= 8 else { return nil }
    return UInt64(digits, radix: 16)
  }

  private var isErase: Bool {
    if case .erase = confirmation.action { return true }
    return false
  }

  private var selectableTargets: [ChipConnection] {
    workspace.probes.filter(workspace.canIdentify).map(ChipConnection.swd)
      + workspace.dfuDevices.filter(workspace.canIdentify).map(ChipConnection.dfu)
      + workspace.devices.map(ChipConnection.uart)
  }

  var body: some View {
    VStack(alignment: .leading, spacing: 12) {
      Text(
        l10n.tr(
          isErase
            ? .init("sheet.erase.title", defaultValue: "Erase Internal Flash?")
            : .init("action.flashFirmware", defaultValue: "Flash Firmware"))
      )
      .font(.headline)

      if case .flash(let file) = confirmation.action {
        Text(file.lastPathComponent)
          .truncationMode(.middle)
          .foregroundStyle(.secondary)
      }
      if let target = confirmation.connection {
        LabeledContent(
          l10n.tr(.init("sheet.hardware.target", defaultValue: "Target")),
          value: workspace.targetLabel(target))
        if let chip = workspace.identifiedHardwareChip {
          Text(chip.details)
            .font(.caption)
            .foregroundStyle(.secondary)
        } else if case .failure(let error) = workspace.hardwareTargetRead {
          Text(error.localizedDescription)
            .foregroundStyle(.secondary)
          Button(l10n.tr(.init("devices.action.readChip", defaultValue: "Read Chip Info"))) {
            readAttempt += 1
          }
          .disabled(workspace.programmerIssue != nil)
        } else {
          ProgressView(
            l10n.tr(.init("status.readingChip", defaultValue: "Reading target chip"))
          )
          .controlSize(.small)
        }
      } else {
        if let issue = workspace.flashSelectionIssue {
          Text(issue).foregroundStyle(TekmorColor.warning)
        }
        HStack(spacing: 8) {
          if !selectableTargets.isEmpty {
            Menu(l10n.tr(.init("sheet.hardware.chooseTarget", defaultValue: "Choose Target…"))) {
              ForEach(selectableTargets, id: \.self) { target in
                Button(workspace.targetLabel(target)) {
                  workspace.selectConfirmationTarget(target)
                }
              }
            }
            .fixedSize()
          }
          Button(l10n.tr(.init("action.refreshDevices", defaultValue: "Refresh Devices"))) {
            workspace.refreshDevices()
          }
          .controlSize(.small)
        }
      }
      if let issue = workspace.programmerIssue {
        Text(issue).foregroundStyle(.secondary)
      }

      if isErase {
        Text(
          l10n.tr(
            .init(
              "sheet.erase.description",
              defaultValue:
                "This erases all firmware and data in the target’s internal Flash. This cannot be undone."
            )))
      }
      if confirmation.binary {
        VStack(alignment: .leading, spacing: 5) {
          HStack(spacing: 6) {
            TextField(
              l10n.tr(
                .init(
                  "sheet.binary.placeholder", defaultValue: "Hex start address, e.g. 0x08000000")),
              text: $address
            )
            .font(.system(.body, design: .monospaced))

            Button {
              address = "0x08000000"
            } label: {
              Text(verbatim: "0x08000000")
            }
            .controlSize(.small)
            .help(
              l10n.tr(
                .init(
                  "sheet.binary.fillDefaultAddress",
                  defaultValue: "Fill standard STM32 internal Flash base address")))
          }

          if !trimmedAddress.isEmpty && value == nil {
            Text(
              l10n.tr(
                .init(
                  "sheet.binary.invalidAddress",
                  defaultValue: "Enter a valid 32-bit hex address, e.g. 0x08000000."))
            )
            .font(.caption)
            .foregroundStyle(TekmorColor.error)
          }
        }
      }

      HStack {
        Spacer()
        Button(l10n.tr(.init("action.cancel", defaultValue: "Cancel"))) {
          workspace.hardwareConfirmation = nil
        }
        .keyboardShortcut(.cancelAction)
        if isErase {
          Button(
            l10n.tr(.init("action.eraseFlash", defaultValue: "Erase Flash")), role: .destructive
          ) {
            workspace.confirmHardwareAction(address: nil)
          }
          .disabled(workspace.identifiedHardwareChip == nil || workspace.programmerIssue != nil)
        } else {
          Button(l10n.tr(.init("action.flashFirmware", defaultValue: "Flash Firmware"))) {
            workspace.confirmHardwareAction(address: value)
          }
          .keyboardShortcut(.defaultAction)
          .disabled(
            workspace.identifiedHardwareChip == nil || workspace.programmerIssue != nil
              || (confirmation.binary && value == nil))
        }
      }
    }
    .padding(20)
    .frame(width: 420)
    .onChange(of: confirmation.id, initial: true) {
      address = confirmation.initialAddress.map { Self.formatHexAddress($0) } ?? ""
    }
    .task(id: ReadTaskID(connection: confirmation.connection, attempt: readAttempt)) {
      await workspace.identifyHardwareTarget(confirmation)
    }
  }

  private static func formatHexAddress(_ value: UInt64) -> String {
    let hex = String(value, radix: 16, uppercase: true)
    let padding = String(repeating: "0", count: max(0, 8 - hex.count))
    return "0x" + padding + hex
  }
}

struct TargetOperationButtons: View {
  let workspace: Workspace
  @Environment(\.l10n) private var l10n

  var body: some View {
    Button(l10n.tr(.init("action.resetTarget", defaultValue: "Reset Target"))) {
      workspace.start(.resetTarget)
    }
    .disabled(!workspace.canResetTarget)
    Button(
      l10n.tr(.init("action.optionBytesEllipsis", defaultValue: "Option Bytes…")),
      action: { workspace.openOptionBytes() }
    )
    .disabled(!workspace.canInspectOptionBytes)
    Button(
      l10n.tr(.init("action.backupFlashEllipsis", defaultValue: "Back Up Flash…")),
      action: workspace.requestDumpFlash
    )
    .disabled(!workspace.canDumpFlash)
    Button(
      l10n.tr(.init("action.eraseFlashEllipsis", defaultValue: "Erase Flash…")),
      action: workspace.requestEraseFlash
    )
    .disabled(!workspace.canEraseFlash)
  }
}
