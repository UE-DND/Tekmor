import SwiftUI
import TekmorCore

struct QuickConfigBar<Trailing: View>: View {
  let workspace: Workspace
  @ViewBuilder var trailing: () -> Trailing
  @Environment(\.l10n) private var l10n
  @Environment(\.workbenchTextScale) private var textScale

  init(workspace: Workspace, @ViewBuilder trailing: @escaping () -> Trailing) {
    self.workspace = workspace
    self.trailing = trailing
  }

  var body: some View {
    HStack(spacing: 8) {
      ViewThatFits(in: .horizontal) {
        fullControls(showsLabels: true)
          .fixedSize(horizontal: true, vertical: false)
        fullControls(showsLabels: false)
          .fixedSize(horizontal: true, vertical: false)
        compactControls
      }
      .disabled(workspace.running)

      Spacer(minLength: 4)

      trailing()
    }
    .fixedSize(horizontal: false, vertical: true)
    .padding(.horizontal, 12)
    .padding(.vertical, 3)
    .frame(minHeight: max(32, 17 * textScale + 10))
    .background(TekmorColor.configBarBackground, ignoresSafeAreaEdges: [])
    .overlay(alignment: .bottom) { HairlineDivider() }
  }

  private func fullControls(showsLabels: Bool) -> some View {
    HStack(spacing: 4) {
      if workspace.project != nil {
        PresetInlineMenu(workspace: workspace, showsLabel: showsLabels)
        TargetInlineMenu(workspace: workspace, showsLabel: showsLabels)
        VerticalHairline(height: 12)
          .padding(.horizontal, 2)
      }
      FlashMethodInlineMenu(workspace: workspace, showsLabel: showsLabels)

      switch workspace.configuration.flash {
      case .swd:
        STLinkProbeInlineMenu(workspace: workspace)
      case .dfu:
        DFUDeviceInlineMenu(workspace: workspace)
      case .uart:
        SerialDeviceInlineMenu(workspace: workspace, forFlashing: true, maxValueWidth: 168)
      }
    }
  }

  private var compactSummary: String {
    let method = workspace.configuration.flash.rawValue.uppercased()
    guard workspace.project != nil,
      let selection = workspace.configuration.cmake.target
        ?? workspace.configuration.cmake.configurePreset
    else { return method }
    return "\(selection) · \(method)"
  }

  private var compactControls: some View {
    let title = l10n.tr(.init("quickbar.configuration", defaultValue: "Project Configuration"))
    return Menu {
      if workspace.project != nil {
        PresetInlineMenu(workspace: workspace, inOverflow: true)
        TargetInlineMenu(workspace: workspace, inOverflow: true)
      }
      FlashMethodInlineMenu(workspace: workspace, inOverflow: true)
      switch workspace.configuration.flash {
      case .swd:
        STLinkProbeInlineMenu(workspace: workspace, inOverflow: true)
      case .dfu:
        DFUDeviceInlineMenu(workspace: workspace, inOverflow: true)
      case .uart:
        SerialDeviceInlineMenu(workspace: workspace, forFlashing: true, inOverflow: true)
      }
    } label: {
      InlineMenuTrigger(
        label: nil,
        value: compactSummary,
        leadingIcon: "slider.horizontal.3",
        maxValueWidth: 180,
        accessibilityTitle: title
      )
    }
    .menuStyle(.button)
    .buttonStyle(.plain)
    .menuIndicator(.hidden)
    .fixedSize()
    .help(workspace.flashHardwareIssue ?? title)
  }

}

// MARK: - Inline Menus

struct PresetInlineMenu: View {
  let workspace: Workspace
  var inOverflow = false
  var showsLabel = true
  @Environment(\.l10n) private var l10n

  var body: some View {
    Menu {
      Picker(
        l10n.tr(.init("quickbar.preset.picker", defaultValue: "Configure Preset")),
        selection: Binding(
          get: { workspace.configuration.cmake.configurePreset },
          set: workspace.setConfigurePreset
        )
      ) {
        Text(l10n.tr(.init("quickbar.preset.useToolchain", defaultValue: "Use Toolchain File")))
          .tag(String?.none)
        ForEach(workspace.presets, id: \.self) { preset in
          Text(preset).tag(Optional(preset))
        }
      }
      .pickerStyle(.inline)

      if workspace.configuration.cmake.configurePreset == nil {
        Divider()
        Picker(
          l10n.tr(.init("inspector.buildType", defaultValue: "Build Type")),
          selection: Binding(
            get: { workspace.configuration.cmake.buildType },
            set: workspace.setBuildType
          )
        ) {
          ForEach(CMakeBuildType.allCases) { type in
            Text(type.rawValue).tag(type)
          }
        }
        .pickerStyle(.menu)
        Button(
          l10n.tr(
            .init("quickbar.preset.toolchainSettings", defaultValue: "Toolchain File Settings…"))
        ) { workspace.showInspector = true }
      }
    } label: {
      if inOverflow {
        Text(l10n.tr(.init("quickbar.preset.picker", defaultValue: "Configure Preset")))
      } else {
        let presetLabel = l10n.tr(.init("quickbar.preset.label", defaultValue: "Preset"))
        InlineMenuTrigger(
          label: showsLabel ? presetLabel : nil,
          value: triggerValue,
          accessibilityTitle: presetLabel
        )
      }
    }
    .menuStyle(.button)
    .buttonStyle(.plain)
    .menuIndicator(.hidden)
    .fixedSize()
    .help(l10n.tr(.init("help.preset", defaultValue: "CMake configure preset or toolchain file")))
  }

  private var triggerValue: String {
    if let preset = workspace.configuration.cmake.configurePreset {
      return preset
    }
    if let toolchain = workspace.configuration.cmake.toolchainFile {
      let name = URL(filePath: toolchain).lastPathComponent
      let buildType = workspace.configuration.cmake.buildType
      return buildType == .debug ? name : "\(name) · \(buildType.rawValue)"
    }
    return l10n.tr(.init("quickbar.preset.chooseToolchain", defaultValue: "Select Toolchain"))
  }
}

struct TargetInlineMenu: View {
  @Bindable var workspace: Workspace
  var inOverflow = false
  var showsLabel = true
  @Environment(\.l10n) private var l10n

  var body: some View {
    let missing = workspace.configuration.cmake.target == nil
    Menu {
      if workspace.targets.isEmpty {
        Text(
          l10n.tr(
            workspace.discoveringTargets
              ? .init("quickbar.target.discovering", defaultValue: "Loading targets…")
              : .init("quickbar.target.notLoaded", defaultValue: "Targets not loaded")))
      } else {
        Picker(
          l10n.tr(.init("quickbar.target.picker", defaultValue: "Firmware Target")),
          selection: $workspace.configuration.cmake.target
        ) {
          if missing {
            Text(l10n.tr(.init("quickbar.target.unselected", defaultValue: "No Target Selected")))
              .tag(String?.none)
          }
          ForEach(workspace.targets, id: \.self) { target in
            Text(target).tag(Optional(target))
          }
        }
        .pickerStyle(.inline)
      }
      Divider()
      Button {
        workspace.start(.inspect)
      } label: {
        Label(
          l10n.tr(.init("quickbar.target.reload", defaultValue: "Reload Targets")),
          systemImage: "arrow.clockwise")
      }
      .disabled(!workspace.canConfigureProject)

      if workspace.buildToolsIssue != nil {
        Button {
          workspace.selectSidebarItem(.tools)
        } label: {
          Label(
            l10n.tr(.init("action.openTools", defaultValue: "Open Toolchains")),
            systemImage: "shippingbox")
        }
      }
    } label: {
      if inOverflow {
        Text(l10n.tr(.init("quickbar.target.picker", defaultValue: "Firmware Target")))
      } else {
        let targetLabel = l10n.tr(.init("quickbar.target.label", defaultValue: "Target"))
        InlineMenuTrigger(
          label: showsLabel ? targetLabel : nil,
          value: workspace.configuration.cmake.target
            ?? l10n.tr(.init("quickbar.target.select", defaultValue: "Select Target")),
          valueColor: missing ? TekmorColor.warning : TekmorColor.textInk,
          dotColor: missing ? TekmorColor.warning : nil,
          accessibilityTitle: targetLabel
        )
      }
    }
    .menuStyle(.button)
    .buttonStyle(.plain)
    .menuIndicator(.hidden)
    .fixedSize()
    .help(l10n.tr(.init("help.target", defaultValue: "Firmware build target")))
  }
}

struct FlashMethodInlineMenu: View {
  let workspace: Workspace
  var inOverflow = false
  var showsLabel = true
  @Environment(\.l10n) private var l10n

  var body: some View {
    Menu {
      Picker(
        l10n.tr(.init("quickbar.flash.picker", defaultValue: "Flash Method")),
        selection: Binding(
          get: { workspace.configuration.flash },
          set: workspace.setFlashMethod
        )
      ) {
        ForEach(FlashMethod.allCases) { method in
          Text(method.title).tag(method)
        }
      }
      .pickerStyle(.inline)
    } label: {
      if inOverflow {
        Text(l10n.tr(.init("quickbar.flash.picker", defaultValue: "Flash Method")))
      } else {
        let flashLabel = l10n.tr(.init("quickbar.flash.label", defaultValue: "Flash"))
        InlineMenuTrigger(
          label: showsLabel ? flashLabel : nil,
          value: workspace.configuration.flash.rawValue.uppercased(),
          accessibilityTitle: flashLabel
        )
      }
    }
    .menuStyle(.button)
    .buttonStyle(.plain)
    .menuIndicator(.hidden)
    .fixedSize()
    .help(workspace.configuration.flash.title)
  }
}

struct STLinkProbeInlineMenu: View {
  let workspace: Workspace
  var inOverflow = false
  @Environment(\.l10n) private var l10n

  private var title: String {
    l10n.tr(.init("quickbar.probe.picker", defaultValue: "ST-LINK Probe"))
  }

  private var triggerValue: String {
    let base: String
    if let probe = workspace.flashProbe, workspace.probeIssue == nil {
      if workspace.probes.count > 1, let serial = probe.serialNumber {
        base = "\(probe.label) · \(serial.suffix(6))"
      } else {
        base = probe.label
      }
    } else if workspace.probes.isEmpty {
      return l10n.tr(.init("issue.noSTLink", defaultValue: "No ST-LINK detected"))
    } else {
      return l10n.tr(.init("quickbar.probe.select", defaultValue: "Select Probe"))
    }
    return workspace.configuration.flashOptions.swdMode == .underReset ? "\(base) · UR" : base
  }

  var body: some View {
    let noProbes = workspace.probes.isEmpty
    let hasActionableIssue = workspace.probeIssue != nil && !noProbes
    Menu {
      if workspace.probes.isEmpty {
        Text(l10n.tr(.init("issue.noSTLink", defaultValue: "No ST-LINK detected")))
      } else {
        ForEach(workspace.probes) { probe in
          let ready = workspace.canIdentify(probe)
          let selected = workspace.flashProbe?.id == probe.id
          Button {
            workspace.selectProbe(probe)
          } label: {
            if selected {
              Label(probeMenuLabel(probe), systemImage: "checkmark")
            } else {
              Text(probeMenuLabel(probe))
            }
          }
          .disabled(!workspace.canStartAction || !ready)
        }
      }

      if let probe = workspace.flashProbe, let chip = workspace.chipReadings[probe.id]?.chip {
        Divider()
        Text("\(chip.title) · \(chip.details)")
      }

      Divider()
      Picker(
        l10n.tr(.init("quickbar.swd.mode", defaultValue: "SWD Mode")),
        selection: Binding(
          get: { workspace.configuration.flashOptions.swdMode },
          set: workspace.setSWDMode
        )
      ) {
        Text(l10n.tr(.init("quickbar.swd.modeNormal", defaultValue: "Normal")))
          .tag(FlashOptions.SWDConnectMode.normal)
        Text(l10n.tr(.init("quickbar.swd.modeUnderReset", defaultValue: "Under Reset (UR)")))
          .tag(FlashOptions.SWDConnectMode.underReset)
      }
      .pickerStyle(.menu)

      Picker(
        l10n.tr(.init("quickbar.swd.frequency", defaultValue: "SWD Frequency")),
        selection: Binding(
          get: { workspace.configuration.flashOptions.swdFrequencyKHz },
          set: workspace.setSWDFrequencyKHz
        )
      ) {
        Text(l10n.tr(.init("quickbar.swd.frequencyAuto", defaultValue: "Auto")))
          .tag(Int?.none)
        ForEach(FlashOptions.swdFrequenciesKHz, id: \.self) { freq in
          Text(formatFrequency(freq)).tag(Optional(freq))
        }
      }
      .pickerStyle(.menu)

      Divider()
      Button {
        workspace.refreshDevices()
      } label: {
        Label(
          l10n.tr(.init("action.refreshDevices", defaultValue: "Refresh Devices")),
          systemImage: "arrow.clockwise")
      }
      Button {
        workspace.selectSidebarItem(.devices)
      } label: {
        Label(
          l10n.tr(.init("help.openDevices", defaultValue: "Open Devices")),
          systemImage: "cable.connector")
      }
    } label: {
      if inOverflow {
        Text(title)
      } else {
        InlineMenuTrigger(
          label: nil,
          value: triggerValue,
          valueColor: hasActionableIssue
            ? TekmorColor.warning
            : (noProbes ? TekmorColor.textSecondary : TekmorColor.textInk),
          dotColor: hasActionableIssue
            ? TekmorColor.warning
            : (noProbes ? TekmorColor.textMuted : TekmorColor.success),
          maxValueWidth: 190,
          accessibilityTitle: title
        )
      }
    }
    .menuStyle(.button)
    .buttonStyle(.plain)
    .menuIndicator(.hidden)
    .fixedSize()
    .help(
      workspace.probeIssue
        ?? workspace.flashProbe.map { probeMenuLabel($0) }
        ?? l10n.tr(
          .init("help.swdProbe", defaultValue: "Probe currently selected for SWD flashing")))
  }

  private func probeMenuLabel(_ probe: STLinkProbe) -> String {
    if let serial = probe.serialNumber {
      return "\(probe.label) · \(serial)"
    }
    return probe.label
  }

  private func formatFrequency(_ kHz: Int) -> String {
    if kHz >= 1000 {
      let mhz = Double(kHz) / 1000.0
      let precision = kHz.isMultiple(of: 1000) ? 0 : 1
      let formatted = mhz.formatted(
        .number.locale(workspace.locale).precision(.fractionLength(precision)))
      return "\(formatted) MHz"
    }
    return "\(kHz.formatted(.number.locale(workspace.locale))) kHz"
  }
}

struct DFUDeviceInlineMenu: View {
  let workspace: Workspace
  var inOverflow = false
  @Environment(\.l10n) private var l10n

  private var title: String {
    l10n.tr(.init("quickbar.dfu.picker", defaultValue: "USB DFU Device"))
  }

  private var triggerValue: String {
    if let dfu = workspace.flashDFU, workspace.dfuIssue == nil {
      if workspace.dfuDevices.count > 1, let serial = dfu.serialNumber {
        return "\(dfu.label) · \(serial.suffix(6))"
      }
      return dfu.label
    }
    if workspace.dfuDevices.isEmpty {
      return l10n.tr(.init("issue.noDFU", defaultValue: "No STM32 USB DFU device detected"))
    }
    return l10n.tr(.init("quickbar.dfu.select", defaultValue: "Select DFU Device"))
  }

  var body: some View {
    let noDevices = workspace.dfuDevices.isEmpty
    let hasActionableIssue = workspace.dfuIssue != nil && !noDevices
    Menu {
      if workspace.dfuDevices.isEmpty {
        Text(l10n.tr(.init("issue.noDFU", defaultValue: "No STM32 USB DFU device detected")))
      } else {
        ForEach(workspace.dfuDevices) { dfu in
          let ready = workspace.canIdentify(dfu)
          let selected = workspace.flashDFU?.id == dfu.id
          Button {
            workspace.selectDFU(dfu)
          } label: {
            if selected {
              Label(dfuMenuLabel(dfu), systemImage: "checkmark")
            } else {
              Text(dfuMenuLabel(dfu))
            }
          }
          .disabled(!workspace.canStartAction || !ready)
        }
      }

      if let dfu = workspace.flashDFU, let chip = workspace.chipReadings[dfu.id]?.chip {
        Divider()
        Text("\(chip.title) · \(chip.details)")
      }

      Divider()
      Button {
        workspace.refreshDevices()
      } label: {
        Label(
          l10n.tr(.init("action.refreshDevices", defaultValue: "Refresh Devices")),
          systemImage: "arrow.clockwise")
      }
      Button {
        workspace.selectSidebarItem(.devices)
      } label: {
        Label(
          l10n.tr(.init("help.openDevices", defaultValue: "Open Devices")),
          systemImage: "cable.connector")
      }
    } label: {
      if inOverflow {
        Text(title)
      } else {
        InlineMenuTrigger(
          label: nil,
          value: triggerValue,
          valueColor: hasActionableIssue
            ? TekmorColor.warning
            : (noDevices ? TekmorColor.textSecondary : TekmorColor.textInk),
          dotColor: hasActionableIssue
            ? TekmorColor.warning
            : (noDevices ? TekmorColor.textMuted : TekmorColor.success),
          maxValueWidth: 190,
          accessibilityTitle: title
        )
      }
    }
    .menuStyle(.button)
    .buttonStyle(.plain)
    .menuIndicator(.hidden)
    .fixedSize()
    .help(
      workspace.dfuIssue
        ?? workspace.flashDFU.map { dfuMenuLabel($0) }
        ?? l10n.tr(
          .init("help.dfuDevice", defaultValue: "USB DFU device currently selected for flashing")))
  }

  private func dfuMenuLabel(_ dfu: DFUDevice) -> String {
    if let serial = dfu.serialNumber {
      return "\(dfu.label) · \(serial)"
    }
    return dfu.label
  }
}

struct SerialDeviceInlineMenu: View {
  let workspace: Workspace
  var compact = false
  var forFlashing = false
  var inOverflow = false
  var maxValueWidth: CGFloat? = nil
  @Environment(\.l10n) private var l10n

  private var device: SerialDevice? {
    forFlashing ? workspace.selectedFlashSerial : workspace.selectedSerial
  }

  private var title: String {
    l10n.tr(
      forFlashing
        ? .init("quickbar.flashPortPicker", defaultValue: "UART Flash Port")
        : .init("quickbar.serial.picker", defaultValue: "Listening Port"))
  }

  var body: some View {
    Menu {
      if workspace.devices.isEmpty {
        Text(
          l10n.tr(.init("quickbar.serial.empty", defaultValue: "No USB serial ports detected")))
      }
      Picker(
        title,
        selection: Binding(
          get: { forFlashing ? workspace.flashSerialPath : workspace.serialPath },
          set: { path in
            if forFlashing {
              workspace.setFlashSerialPath(path)
            } else {
              workspace.setSerialPath(path)
            }
          }
        )
      ) {
        Text(l10n.tr(.init("quickbar.serial.none", defaultValue: "No Port Selected"))).tag(
          String?.none)
        ForEach(workspace.devices) { device in
          Text(device.displayName).tag(Optional(device.id))
        }
      }
      .pickerStyle(.inline)

      if forFlashing {
        Divider()
        Picker(
          l10n.tr(.init("quickbar.uart.flashBaud", defaultValue: "Bootloader Baud Rate")),
          selection: Binding(
            get: { workspace.configuration.flashOptions.uartBaudRate },
            set: workspace.setUARTFlashBaudRate
          )
        ) {
          ForEach(FlashOptions.uartBaudRates, id: \.self) { rate in
            Text(verbatim: "\(rate)").tag(rate)
          }
        }
        .pickerStyle(.menu)
      }

      Divider()
      Button {
        workspace.refreshDevices()
      } label: {
        Label(
          l10n.tr(.init("quickbar.serial.refresh", defaultValue: "Refresh Serial Ports")),
          systemImage: "arrow.clockwise")
      }
      Button {
        workspace.selectSidebarItem(.devices)
      } label: {
        Label(
          l10n.tr(.init("help.openDevices", defaultValue: "Open Devices")),
          systemImage: "cable.connector")
      }
    } label: {
      let noDevices = workspace.devices.isEmpty
      let hasActionableIssue = device == nil && !noDevices
      let portSymbol = noDevices ? "cable.connector.slash" : "cable.connector"
      let iconColor = hasActionableIssue ? TekmorColor.warning : TekmorColor.textTertiary
      let dotColor: Color? =
        if !forFlashing {
          nil
        } else if device != nil {
          TekmorColor.success
        } else {
          hasActionableIssue ? TekmorColor.warning : TekmorColor.textMuted
        }
      let triggerValue: String =
        if let device {
          device.label
        } else if noDevices {
          l10n.tr(.init("quickbar.serial.noDevice", defaultValue: "No Serial Port"))
        } else if forFlashing {
          l10n.tr(.init("quickbar.selectFlashPort", defaultValue: "Select Flash Port"))
        } else {
          l10n.tr(.init("quickbar.serial.selectMonitor", defaultValue: "Select Listen Port"))
        }

      if inOverflow {
        Text(title)
      } else if compact {
        Image(systemName: portSymbol)
          .foregroundStyle(device == nil ? iconColor : TekmorColor.textSecondary)
          .frame(width: 20, height: 22)
          .accessibilityLabel(title)
          .accessibilityValue(triggerValue)
      } else {
        InlineMenuTrigger(
          label: nil,
          value: triggerValue,
          valueColor: hasActionableIssue
            ? TekmorColor.warning
            : (device == nil ? TekmorColor.textSecondary : TekmorColor.textInk),
          dotColor: dotColor,
          leadingIcon: forFlashing ? nil : portSymbol,
          leadingIconColor: iconColor,
          monospaced: device != nil,
          maxValueWidth: maxValueWidth,
          accessibilityTitle: title
        )
      }
    }
    .menuStyle(.button)
    .buttonStyle(.plain)
    .menuIndicator(.hidden)
    .fixedSize()
    .accessibilityIdentifier(forFlashing ? "serial.flashPort" : "serial.listeningPort")
    .help(
      (forFlashing ? workspace.flashHardwareIssue : workspace.serialSelectionIssue)
        ?? device?.displayName
        ?? l10n.tr(
          forFlashing
            ? .init("help.selectFlashSerial", defaultValue: "Select serial port for UART flashing")
            : .init("help.selectMonitorSerial", defaultValue: "Select serial port for listening")))
  }
}

struct SerialFramingInlineMenu: View {
  let workspace: Workspace
  var showsSummary = true
  @Environment(\.l10n) private var l10n

  var body: some View {
    Menu {
      Picker(
        l10n.tr(.init("quickbar.framing.baud", defaultValue: "Baud Rate")),
        selection: Binding(
          get: { workspace.configuration.serial.baud },
          set: { rate in workspace.updateSerialSettings { $0.baud = rate } }
        )
      ) {
        ForEach(SerialSettings.baudRates, id: \.self) { rate in
          Text(verbatim: "\(rate)").tag(rate)
        }
      }
      .pickerStyle(.menu)

      Picker(
        l10n.tr(.init("quickbar.framing.parity", defaultValue: "Parity")),
        selection: Binding(
          get: { workspace.configuration.serial.parity },
          set: { parity in workspace.updateSerialSettings { $0.parity = parity } }
        )
      ) {
        Text(l10n.tr(.init("quickbar.framing.parityNone", defaultValue: "None (N)"))).tag(
          SerialSettings.Parity.none)
        Text(l10n.tr(.init("quickbar.framing.parityEven", defaultValue: "Even (E)"))).tag(
          SerialSettings.Parity.even)
        Text(l10n.tr(.init("quickbar.framing.parityOdd", defaultValue: "Odd (O)"))).tag(
          SerialSettings.Parity.odd)
      }
      .pickerStyle(.menu)

      Picker(
        l10n.tr(.init("quickbar.framing.stopBits", defaultValue: "Stop Bits")),
        selection: Binding(
          get: { workspace.configuration.serial.stopBits },
          set: { stopBits in workspace.updateSerialSettings { $0.stopBits = stopBits } }
        )
      ) {
        Text(l10n.tr(.init("quickbar.framing.stopBits1", defaultValue: "1 bit"))).tag(1)
        Text(l10n.tr(.init("quickbar.framing.stopBits2", defaultValue: "2 bits"))).tag(2)
      }
      .pickerStyle(.menu)
    } label: {
      InlineMenuTrigger(
        label: nil,
        value: showsSummary
          ? workspace.serialFramingSummary
          : l10n.tr(.init("serial.settings", defaultValue: "Serial Settings")),
        valueColor: showsSummary ? TekmorColor.textSecondary : TekmorColor.brand,
        monospaced: showsSummary
      )
    }
    .menuStyle(.button)
    .buttonStyle(.plain)
    .menuIndicator(.hidden)
    .fixedSize()
    .help(
      l10n.tr(
        .init(
          "help.framingDisconnected", defaultValue: "Listening baud rate, parity, and stop bits"))
    )
  }
}

// MARK: - Borderless Trigger Appearance

struct InlineMenuTrigger: View {
  let label: String?
  let value: String
  var valueColor: Color = TekmorColor.textInk
  var dotColor: Color? = nil
  var leadingIcon: String? = nil
  var leadingIconColor: Color = TekmorColor.textTertiary
  var monospaced: Bool = false
  var maxValueWidth: CGFloat? = nil
  var accessibilityTitle: String? = nil

  @State private var hovered = false
  @Environment(\.l10n) private var l10n
  @Environment(\.workbenchTextScale) private var textScale

  var body: some View {
    HStack(spacing: 4.5) {
      if let dotColor {
        Circle()
          .fill(dotColor)
          .frame(width: 5.5, height: 5.5)
      }
      if let leadingIcon {
        Image(systemName: leadingIcon)
          .font(.system(size: 11 * textScale, weight: .medium))
          .foregroundStyle(leadingIconColor)
      }
      if let label {
        Text(label)
          .font(.system(size: 12 * textScale))
          .foregroundStyle(TekmorColor.textTertiary)
      }
      Text(value)
        .font(
          monospaced
            ? .system(size: 12 * textScale, weight: .medium, design: .monospaced)
            : .system(size: 12 * textScale, weight: .medium)
        )
        .foregroundStyle(valueColor)
        .lineLimit(1)
        .truncationMode(.middle)
        .frame(maxWidth: maxValueWidth, alignment: .leading)
      Image(systemName: "chevron.up.chevron.down")
        .font(.system(size: 7.5, weight: .semibold))
        .foregroundStyle(TekmorColor.textTertiary)
    }
    .padding(.horizontal, 6)
    .padding(.vertical, 3.5)
    .background(
      hovered ? TekmorColor.hoverFill : .clear,
      in: RoundedRectangle(cornerRadius: TekmorRadius.control, style: .continuous)
    )
    .contentShape(Rectangle())
    .onHover { hovered = $0 }
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(
      accessibilityTitle ?? label
        ?? l10n.tr(.init("accessibility.serialParams", defaultValue: "Serial parameters"))
    )
    .accessibilityValue(value)
  }
}
