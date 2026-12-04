import SwiftUI
import TekmorCore

/// Flat native macOS resource list for connected USB Serial devices and ST-LINK probes.
/// Zero floating cards, zero icon boxes, zero pill clutter.
struct DevicesView: View {
  @Bindable var workspace: Workspace
  @Environment(\.l10n) private var l10n

  var body: some View {
    ScrollView {
      VStack(alignment: .leading, spacing: 24) {
        serialDevicesSection
        stlinkProbesSection
        dfuDevicesSection
      }
      .padding(.horizontal, 24)
      .padding(.vertical, 20)
      .frame(maxWidth: .infinity, alignment: .leading)
    }
    .background(TekmorColor.workspaceBackground)
  }

  private var serialDevicesSection: some View {
    VStack(alignment: .leading, spacing: 0) {
      sectionHeader(
        title: l10n.tr(.init("devices.section.usbSerial", defaultValue: "USB Serial Ports")),
        count: workspace.devices.count
      )

      HairlineDivider()

      if workspace.devices.isEmpty {
        emptyRow(
          icon: "cable.connector.slash",
          text: l10n.tr(
            .init(
              "devices.empty.serialGeneric",
              defaultValue:
                "No USB serial devices detected. Connect a USB-to-serial adapter with voltage levels suitable for your board."
            ))
        )
      } else {
        ForEach(Array(workspace.devices.enumerated()), id: \.element.id) { index, device in
          let isMonitorPort = workspace.selectedSerial?.id == device.id
          let isFlashPort = workspace.selectedFlashSerial?.id == device.id
          let isMonitoring = isMonitorPort && workspace.serialConnected
          let statuses = serialStatuses(
            isMonitoring: isMonitoring, isMonitorPort: isMonitorPort, isFlashPort: isFlashPort)
          FlatDeviceRow(
            icon: "cable.connector",
            iconColor: isMonitoring
              ? TekmorColor.success
              : ((isMonitorPort || isFlashPort) ? TekmorColor.brand : TekmorColor.textSecondary),
            title: device.displayName,
            subtitle: device.id,
            connectionID: device.registryID,
            reading: workspace.chipReadings[device.registryID],
            workspace: workspace,
            statuses: statuses
          ) {
            HStack(spacing: 8) {
              readButton(.uart(device))
              if !isFlashPort || workspace.configuration.flash != .uart {
                Button(
                  l10n.tr(.init("devices.action.useForFlashing", defaultValue: "Use for Flashing"))
                ) {
                  workspace.useSerialForFlashing(device)
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
                .disabled(!workspace.canStartAction)
              }
              if !isMonitorPort {
                Button(
                  l10n.tr(.init("devices.action.useForMonitor", defaultValue: "Use for Listening"))
                ) {
                  workspace.setSerialPath(device.id)
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
                .disabled(!workspace.canSelectMonitorPort)
              }
              Button(
                l10n.tr(
                  isMonitoring
                    ? .init("action.disconnect", defaultValue: "Stop Listening")
                    : .init("devices.action.openMonitor", defaultValue: "Listen"))
              ) {
                if isMonitoring {
                  workspace.toggleSerial()
                } else {
                  workspace.selectDeviceAndMonitor(device)
                }
              }
              .buttonStyle(.borderedProminent)
              .tint(TekmorColor.ctaBottom)
              .controlSize(.small)
              .disabled(!workspace.canSelectMonitorPort)
              if isMonitorPort {
                Button(l10n.tr(.init("pane.serial", defaultValue: "Serial Monitor"))) {
                  workspace.openSerialMonitor(for: device)
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
              }
            }
          }

          if index < workspace.devices.count - 1 {
            HairlineDivider().padding(.leading, 38)
          }
        }
      }
    }
  }

  private var stlinkProbesSection: some View {
    VStack(alignment: .leading, spacing: 0) {
      sectionHeader(
        title: l10n.tr(.init("devices.section.stlink", defaultValue: "ST-LINK Probes")),
        count: workspace.probes.count
      )

      HairlineDivider()

      if workspace.probes.count > 1
        && workspace.probes.contains(where: { !workspace.canIdentify($0) })
      {
        FlatCalloutStrip(
          icon: "exclamationmark.triangle.fill",
          message: l10n.tr(
            .init(
              "devices.warning.multipleProbes",
              defaultValue:
                "Multiple ST-LINK probes detected. Keep only the target probe connected before SWD flashing."
            )),
          accent: TekmorColor.warning,
          background: TekmorColor.warningSubtle
        )
        HairlineDivider()
      }

      if workspace.probes.isEmpty {
        emptyRow(
          icon: "bolt.slash",
          text: l10n.tr(
            .init(
              "devices.empty.stlink",
              defaultValue: "No ST-LINK debug probes detected (required for SWD flashing only)."))
        )
      } else {
        ForEach(Array(workspace.probes.enumerated()), id: \.element.id) { index, probe in
          let ready = workspace.canIdentify(probe)
          let selected = workspace.flashProbe?.id == probe.id
          let reading = workspace.chipReadings[probe.id]
          let probeStatuses: [DeviceRowStatus] =
            if selected {
              [
                DeviceRowStatus(
                  text: l10n.tr(.init("devices.status.selectedProbe", defaultValue: "Selected")),
                  color: ready ? TekmorColor.success : TekmorColor.warning)
              ]
            } else if !ready {
              [
                DeviceRowStatus(
                  text: l10n.tr(
                    .init("devices.status.ambiguousProbe", defaultValue: "Cannot Distinguish")),
                  color: TekmorColor.warning)
              ]
            } else {
              []
            }
          FlatDeviceRow(
            icon: "bolt.fill",
            iconColor: ready ? TekmorColor.success : TekmorColor.warning,
            title: probe.label,
            subtitle: reading?.chip?.probeSerialNumber ?? probe.serialNumber
              ?? String(format: "Registry ID · 0x%llX", probe.id),
            connectionID: probe.id,
            reading: reading,
            workspace: workspace,
            statuses: probeStatuses
          ) {
            HStack(spacing: 8) {
              readButton(.swd(probe))
              Button(l10n.tr(.init("action.optionBytesEllipsis", defaultValue: "Option Bytes…"))) {
                workspace.openOptionBytes(for: .swd(probe))
              }
              .buttonStyle(.bordered)
              .controlSize(.small)
              .disabled(!workspace.canInspectOptionBytes(for: .swd(probe)))
              if !selected || workspace.configuration.flash != .swd {
                Button(
                  l10n.tr(
                    workspace.configuration.flash != .swd
                      ? .init("devices.action.useForFlashing", defaultValue: "Use for Flashing")
                      : .init("devices.action.selectProbe", defaultValue: "Select Probe"))
                ) {
                  workspace.useProbeForFlashing(probe)
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
                .disabled(!workspace.canStartAction || !ready)
              }
            }
          }

          if index < workspace.probes.count - 1 {
            HairlineDivider().padding(.leading, 38)
          }
        }
      }
    }
  }

  private var dfuDevicesSection: some View {
    VStack(alignment: .leading, spacing: 0) {
      sectionHeader(
        title: l10n.tr(.init("devices.section.dfu", defaultValue: "USB DFU Devices")),
        count: workspace.dfuDevices.count
      )

      HairlineDivider()

      if workspace.dfuDevices.count > 1
        && workspace.dfuDevices.contains(where: { !workspace.canIdentify($0) })
      {
        FlatCalloutStrip(
          icon: "exclamationmark.triangle.fill",
          message: l10n.tr(
            .init(
              "devices.warning.multipleDFU",
              defaultValue:
                "Multiple STM32 USB DFU devices detected. Keep only the target board connected before DFU flashing."
            )),
          accent: TekmorColor.warning,
          background: TekmorColor.warningSubtle
        )
        HairlineDivider()
      }

      if workspace.dfuDevices.isEmpty {
        emptyRow(
          icon: "cpu",
          text: l10n.tr(
            .init(
              "devices.empty.dfu",
              defaultValue:
                "No STM32 USB DFU devices detected (BOOT0 high / USB bootloader mode, VID 0x0483 PID 0xDF11)."
            ))
        )
      } else {
        ForEach(Array(workspace.dfuDevices.enumerated()), id: \.element.id) { index, dfu in
          let ready = workspace.canIdentify(dfu)
          let selected = workspace.flashDFU?.id == dfu.id
          let reading = workspace.chipReadings[dfu.id]
          let dfuStatuses: [DeviceRowStatus] =
            if selected {
              [
                DeviceRowStatus(
                  text: l10n.tr(.init("devices.status.selectedProbe", defaultValue: "Selected")),
                  color: ready ? TekmorColor.success : TekmorColor.warning)
              ]
            } else if !ready {
              [
                DeviceRowStatus(
                  text: l10n.tr(
                    .init("devices.status.ambiguousProbe", defaultValue: "Cannot Distinguish")),
                  color: TekmorColor.warning)
              ]
            } else {
              []
            }
          FlatDeviceRow(
            icon: "cpu",
            iconColor: ready ? TekmorColor.success : TekmorColor.warning,
            title: dfu.label,
            subtitle: dfu.serialNumber ?? String(format: "Registry ID · 0x%llX", dfu.id),
            connectionID: dfu.id,
            reading: reading,
            workspace: workspace,
            statuses: dfuStatuses
          ) {
            HStack(spacing: 8) {
              readButton(.dfu(dfu))
              Button(l10n.tr(.init("action.optionBytesEllipsis", defaultValue: "Option Bytes…"))) {
                workspace.openOptionBytes(for: .dfu(dfu))
              }
              .buttonStyle(.bordered)
              .controlSize(.small)
              .disabled(!workspace.canInspectOptionBytes(for: .dfu(dfu)))
              if !selected || workspace.configuration.flash != .dfu {
                Button(
                  l10n.tr(
                    workspace.configuration.flash != .dfu
                      ? .init("devices.action.useForFlashing", defaultValue: "Use for Flashing")
                      : .init("devices.action.selectDFU", defaultValue: "Select Device"))
                ) {
                  workspace.useDFUForFlashing(dfu)
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
                .disabled(!workspace.canStartAction || !ready)
              }
            }
          }

          if index < workspace.dfuDevices.count - 1 {
            HairlineDivider().padding(.leading, 38)
          }
        }
      }
    }
  }

  private func readButton(_ connection: ChipConnection) -> some View {
    let hasReadChip = workspace.chipReadings[connection.id]?.chip != nil
    let title = l10n.tr(
      hasReadChip
        ? .init("devices.action.rereadChip", defaultValue: "Re-read Chip Info")
        : .init("devices.action.readChip", defaultValue: "Read Chip Info"))
    return HStack(spacing: 8) {
      if workspace.programmerIssue != nil
        || workspace.chipReadings[connection.id]?.needsTool == true
      {
        Button(l10n.tr(.init("devices.action.openTools", defaultValue: "Open Tools"))) {
          workspace.selectSidebarItem(.tools)
        }
        .buttonStyle(.plain)
        .foregroundStyle(TekmorColor.brand)
      }
      Button(title) {
        workspace.readChip(connection)
      }
      .buttonStyle(.bordered)
      .controlSize(.small)
      .disabled(!workspace.canReadChip(connection) || workspace.programmerIssue != nil)
      .help(workspace.programmerIssue ?? title)
    }
  }

  private func sectionHeader(title: String, count: Int) -> some View {
    HStack(spacing: 6) {
      Text(title)
        .font(.system(size: 12, weight: .semibold))
        .foregroundStyle(TekmorColor.textSecondary)
      if count > 0 {
        Text("\(count)")
          .font(.system(size: 11, weight: .medium, design: .monospaced))
          .foregroundStyle(TekmorColor.textTertiary)
      }
      Spacer()
    }
    .padding(.bottom, 8)
  }

  private func serialStatuses(
    isMonitoring: Bool, isMonitorPort: Bool, isFlashPort: Bool
  ) -> [DeviceRowStatus] {
    var result: [DeviceRowStatus] = []
    if isMonitoring {
      result.append(
        DeviceRowStatus(
          text: l10n.tr(.init("devices.status.monitoring", defaultValue: "Listening")),
          color: TekmorColor.success))
    } else if isMonitorPort {
      result.append(
        DeviceRowStatus(
          text: l10n.tr(.init("devices.status.monitorPort", defaultValue: "Listening Port")),
          color: TekmorColor.brand))
    }
    if isFlashPort {
      result.append(
        DeviceRowStatus(
          text: l10n.tr(.init("devices.status.flashPort", defaultValue: "UART Flash")),
          color: TekmorColor.primaryTonal))
    }
    return result
  }

  private func emptyRow(icon: String, text: String) -> some View {
    HStack(spacing: 10) {
      Image(systemName: icon)
        .font(.system(size: 13))
        .foregroundStyle(TekmorColor.textTertiary)
        .frame(width: 20, alignment: .center)
      Text(text)
        .font(.system(size: 12.5))
        .foregroundStyle(TekmorColor.textSecondary)
      Spacer()
    }
    .padding(.vertical, 14)
  }
}

private struct DeviceRowStatus: Identifiable {
  let id = UUID()
  let text: String
  let color: Color
}

private struct FlatDeviceRow<Trailing: View>: View {
  let icon: String
  let iconColor: Color
  let title: String
  let subtitle: String
  let connectionID: UInt64
  let reading: ChipReadStatus?
  let workspace: Workspace
  let statuses: [DeviceRowStatus]
  @ViewBuilder let trailing: () -> Trailing
  @State private var hovered = false
  @Environment(\.l10n) private var l10n

  var body: some View {
    HStack(spacing: 12) {
      Image(systemName: icon)
        .font(.system(size: 14, weight: .medium))
        .foregroundStyle(iconColor)
        .frame(width: 20, alignment: .center)

      VStack(alignment: .leading, spacing: 2) {
        HStack(spacing: 10) {
          Text(title)
            .font(.system(size: 13, weight: .semibold, design: .monospaced))
            .foregroundStyle(TekmorColor.textInk)

          ForEach(statuses) { status in
            InlineStatusIndicator(
              text: status.text,
              color: status.color,
              textColor: status.color
            )
          }
        }

        Text(subtitle)
          .font(.system(size: 11.5, design: .monospaced))
          .foregroundStyle(TekmorColor.textTertiary)
          .lineLimit(1)
          .truncationMode(.middle)
        if let reading {
          switch reading {
          case .reading:
            Text(l10n.tr(.init("devices.readingChip", defaultValue: "Reading chip information…")))
              .foregroundStyle(TekmorColor.brand)
          case .ready(let chip):
            Text(
              chip.title + " · " + chip.details
                + (chip.flashBytes == nil
                  ? " · "
                    + l10n.tr(
                      .init("devices.unknownFlashCapacity", defaultValue: "Flash size unknown"))
                  : "")
            )
            .foregroundStyle(TekmorColor.textSecondary)
            .textSelection(.enabled)
          case .needsTool(let message), .failed(let message):
            Text(workspace.chipMessage(for: connectionID, fallback: message))
              .foregroundStyle(TekmorColor.textSecondary)
          }
        }
      }
      .font(.system(size: 11.5))

      Spacer(minLength: 10)

      trailing()
    }
    .padding(.horizontal, 6)
    .padding(.vertical, 11)
    .background(
      hovered ? TekmorColor.hoverFill : .clear,
      in: RoundedRectangle(cornerRadius: TekmorRadius.control, style: .continuous)
    )
    .onHover { hovered = $0 }
  }
}
