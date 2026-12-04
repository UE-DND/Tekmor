import SwiftUI
import TekmorCore

struct HardwareConfirmationSheet: View {
  private struct ReadTaskID: Equatable {
    let connection: ChipConnection?
    let attempt: Int
  }

  let workspace: Workspace
  let confirmation: Workspace.HardwareConfirmation
  @State private var address: String
  @State private var readAttempt = 0
  @Environment(\.l10n) private var l10n

  init(workspace: Workspace, confirmation: Workspace.HardwareConfirmation) {
    self.workspace = workspace
    self.confirmation = confirmation
    _address = State(
      initialValue: confirmation.initialAddress.map { String(format: "0x%08llX", $0) } ?? "")
  }

  private var trimmedAddress: String {
    address.trimmingCharacters(in: .whitespacesAndNewlines)
  }

  private var value: UInt64? {
    let input = trimmedAddress.lowercased()
    let digits = input.hasPrefix("0x") ? input.dropFirst(2) : input[...]
    guard !digits.isEmpty, digits.count <= 8 else { return nil }
    return UInt64(digits, radix: 16)
  }

  private var activeConfirmation: Workspace.HardwareConfirmation {
    workspace.hardwareConfirmation ?? confirmation
  }

  private var isErase: Bool {
    if case .erase = activeConfirmation.action { return true }
    return false
  }

  private var selectableTargets: [ChipConnection] {
    workspace.probes.filter(workspace.canIdentify).map(ChipConnection.swd)
      + workspace.dfuDevices.filter(workspace.canIdentify).map(ChipConnection.dfu)
      + workspace.devices.map(ChipConnection.uart)
  }

  var body: some View {
    let current = activeConfirmation
    VStack(alignment: .leading, spacing: 12) {
      Text(
        l10n.tr(
          isErase
            ? .init("sheet.erase.title", defaultValue: "Erase Internal Flash?")
            : .init("action.flashFirmware", defaultValue: "Flash Firmware"))
      )
      .font(.headline)

      if case .flash(let file) = current.action {
        Text(file.lastPathComponent)
          .truncationMode(.middle)
          .foregroundStyle(.secondary)
      }
      if let target = current.connection {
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
              ForEach(Array(selectableTargets.enumerated()), id: \.offset) { _, target in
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
                "This erases all firmware and stored data in the target's internal Flash.")))
      }
      if current.binary {
        VStack(alignment: .leading, spacing: 5) {
          HStack(spacing: 6) {
            TextField(
              l10n.tr(
                .init(
                  "sheet.binary.placeholder", defaultValue: "Hex start address, e.g. 0x08000000")),
              text: $address
            )
            .font(.system(.body, design: .monospaced))

            Button("0x08000000") {
              address = "0x08000000"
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
              || (current.binary && value == nil))
        }
      }
    }
    .padding(20)
    .frame(width: 420)
    .task(id: ReadTaskID(connection: current.connection, attempt: readAttempt)) {
      await workspace.identifyHardwareTarget(current)
    }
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
      l10n.tr(.init("action.backupFlashEllipsis", defaultValue: "Backup Flash…")),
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
