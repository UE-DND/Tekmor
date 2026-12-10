import SwiftUI
import TekmorCore

struct ProjectInspectorView: View {
  let workspace: Workspace
  @Environment(\.l10n) private var l10n
  @Environment(\.workbenchTextScale) private var textScale

  var body: some View {
    ScrollView {
      VStack(alignment: .leading, spacing: 0) {
        if workspace.project != nil && workspace.configuration.cmake.configurePreset == nil {
          toolchainSection
          HairlineDivider()
        }

        hardwareSection
        HairlineDivider()

        if let artifact = workspace.lastArtifact {
          artifactSection(artifact)
        } else {
          VStack(alignment: .leading, spacing: 6) {
            sectionTitle(
              l10n.tr(.init("inspector.recentArtifact", defaultValue: "Latest Firmware")))
            Text(
              l10n.tr(
                .init(
                  "inspector.firmwareEmpty",
                  defaultValue: "Firmware details appear here after building or choosing a file."))
            )
            .font(.system(size: 11.5 * textScale))
            .foregroundStyle(TekmorColor.textSecondary)
          }
          .frame(maxWidth: .infinity, alignment: .leading)
          .padding(14)
        }
      }
    }
    .background(TekmorColor.chromeBackground)
  }

  private var hardwareSection: some View {
    let target = workspace.currentTarget
    let reading = target.flatMap { workspace.chipReadings[$0.id] }
    let programmerNeedsSetup = workspace.programmerIssue != nil
    let canReadTarget = !workspace.loadingCube && (target.map(workspace.canReadChip) ?? false)

    return VStack(alignment: .leading, spacing: 8) {
      HStack(spacing: 4) {
        sectionTitle(l10n.tr(.init("inspector.targetHardware", defaultValue: "Target Hardware")))
        Spacer()
        if let target {
          if reading != nil, reading?.needsTool != true, !programmerNeedsSetup {
            let title = l10n.tr(
              reading?.chip != nil
                ? .init("devices.action.rereadChip", defaultValue: "Re-read Chip Info")
                : .init("devices.action.readChip", defaultValue: "Read Chip Info"))
            Button(title, systemImage: "arrow.clockwise") {
              workspace.readChip(target)
            }
            .labelStyle(.iconOnly)
            .buttonStyle(TekmorIconButtonStyle())
            .disabled(!canReadTarget)
            .help(title)
          }

          let title = l10n.tr(.init("action.optionBytesEllipsis", defaultValue: "Option Bytes…"))
          Button(title, systemImage: "cpu") {
            workspace.openOptionBytes(for: target)
          }
          .labelStyle(.iconOnly)
          .buttonStyle(TekmorIconButtonStyle())
          .disabled(!workspace.canInspectOptionBytes(for: target))
          .help(title)
        } else {
          let title = l10n.tr(.init("action.refreshDevices", defaultValue: "Refresh Devices"))
          Button(title, systemImage: "arrow.clockwise", action: workspace.refreshDevices)
            .labelStyle(.iconOnly)
            .buttonStyle(TekmorIconButtonStyle())
            .help(title)
        }
      }

      if let target {
        LabeledContent(l10n.tr(.init("quickbar.flash.label", defaultValue: "Flash"))) {
          Text(workspace.configuration.flash.rawValue.uppercased())
            .foregroundStyle(TekmorColor.textPrimary)
        }
        .font(.system(size: 11.5 * textScale))
        .foregroundStyle(TekmorColor.textSecondary)

        Label {
          Text(workspace.targetLabel(target))
            .font(.system(size: 12 * textScale, weight: .medium, design: .monospaced))
            .foregroundStyle(TekmorColor.textInk)
            .fixedSize(horizontal: false, vertical: true)
            .textSelection(.enabled)
        } icon: {
          Image(systemName: "circle.fill")
            .font(.system(size: 6))
            .foregroundStyle(TekmorColor.success)
        }

        switch reading {
        case .reading:
          InlineStatusIndicator(
            text: l10n.tr(.init("devices.readingChip", defaultValue: "Reading chip information…")),
            color: TekmorColor.brand,
            textColor: TekmorColor.brand,
            spinning: true
          )
        case .ready(let chip):
          chipDetails(chip)
        case .needsTool(let message) where programmerNeedsSetup, .failed(let message):
          Text(workspace.chipMessage(for: target.id, fallback: message))
            .font(.system(size: 11 * textScale))
            .foregroundStyle(TekmorColor.textSecondary)
            .fixedSize(horizontal: false, vertical: true)
        case .needsTool, nil:
          if !programmerNeedsSetup {
            Button(l10n.tr(.init("devices.action.readChip", defaultValue: "Read Chip Info"))) {
              workspace.readChip(target)
            }
            .buttonStyle(.bordered)
            .controlSize(.small)
            .disabled(!canReadTarget)
          }
        }

        if programmerNeedsSetup {
          let title = l10n.tr(.init("devices.action.openTools", defaultValue: "Open Toolchains"))
          Button(title) { workspace.selectSidebarItem(.tools) }
            .buttonStyle(.bordered)
            .controlSize(.small)
            .help(workspace.programmerIssue ?? title)
        }
      } else {
        Text(
          workspace.flashHardwareIssue
            ?? l10n.tr(
              .init(
                "inspector.noTargetConnected",
                defaultValue: "Connect an ST-LINK, USB DFU, or serial device to inspect the chip.")
            )
        )
        .font(.system(size: 11.5 * textScale))
        .foregroundStyle(TekmorColor.textSecondary)
        .fixedSize(horizontal: false, vertical: true)

        Button {
          workspace.selectSidebarItem(.devices)
        } label: {
          Label(
            l10n.tr(.init("help.openDevices", defaultValue: "Open Devices")),
            systemImage: "cable.connector")
        }
        .buttonStyle(.bordered)
        .controlSize(.small)
      }
    }
    .frame(maxWidth: .infinity, alignment: .leading)
    .padding(14)
  }

  private func chipDetails(_ chip: ChipInformation) -> some View {
    VStack(alignment: .leading, spacing: 5) {
      Text(chip.title)
        .font(.system(size: 12 * textScale, weight: .semibold, design: .monospaced))
        .foregroundStyle(TekmorColor.textInk)
        .textSelection(.enabled)

      chipField(.init("inspector.chipID", defaultValue: "Device ID"), value: chip.idLabel)
      if let flashBytes = chip.flashBytes {
        chipField(
          .init("inspector.chipFlash", defaultValue: "Flash Capacity"),
          value: workspace.formatBytes(flashBytes))
      }
      if let revision = chip.revision {
        chipField(.init("inspector.chipRevision", defaultValue: "Revision"), value: revision)
      }
      if let voltage = chip.voltage {
        chipField(.init("inspector.chipVoltage", defaultValue: "Voltage"), value: voltage)
      }
      if let bootloader = chip.bootloader {
        chipField(.init("inspector.chipBootloader", defaultValue: "Bootloader"), value: bootloader)
      }
    }
    .padding(.top, 2)
  }

  private func chipField(_ label: LocalizedStringResource, value: String) -> some View {
    LabeledContent(l10n.tr(label)) {
      Text(value)
        .monospaced()
        .foregroundStyle(TekmorColor.textPrimary)
        .textSelection(.enabled)
    }
    .font(.system(size: 11 * textScale))
    .foregroundStyle(TekmorColor.textSecondary)
  }

  private var toolchainSection: some View {
    VStack(alignment: .leading, spacing: 8) {
      sectionTitle(l10n.tr(.init("inspector.toolchainFile", defaultValue: "CMake Toolchain File")))
      Button(action: workspace.chooseCMakeToolchain) {
        HStack {
          Text(
            workspace.configuration.cmake.toolchainFile
              ?? l10n.tr(
                .init(
                  "inspector.selectToolchainPlaceholder",
                  defaultValue: "Select a .cmake file in the project…"))
          )
          .lineLimit(1)
          .truncationMode(.middle)
          Spacer(minLength: 4)
          Image(systemName: "ellipsis")
        }
      }
      .buttonStyle(.bordered)
      .controlSize(.small)
      .disabled(!workspace.canStartAction)
      .help(
        workspace.configuration.cmake.toolchainFile
          ?? l10n.tr(
            .init(
              "inspector.selectToolchainHelp",
              defaultValue: "Choose a toolchain file for projects without CMake presets")))

      HStack {
        Text(l10n.tr(.init("inspector.buildType", defaultValue: "Build Type")))
          .font(.system(size: 11.5 * textScale))
          .foregroundStyle(TekmorColor.textSecondary)
        Spacer()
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
        .labelsHidden()
        .controlSize(.small)
        .fixedSize()
        .disabled(!workspace.canStartAction)
      }
    }
    .padding(14)
  }

  private func artifactSection(_ artifact: URL) -> some View {
    VStack(alignment: .leading, spacing: 10) {
      HStack(spacing: 4) {
        sectionTitle(
          l10n.tr(.init("inspector.recentArtifact", defaultValue: "Latest Firmware")))
        Spacer()
        Menu {
          Button(l10n.tr(.init("action.exportHEX", defaultValue: "Export as Intel HEX (.hex)…"))) {
            workspace.exportArtifact(as: .hex)
          }
          Button(l10n.tr(.init("action.exportBIN", defaultValue: "Export as Binary (.bin)…"))) {
            workspace.exportArtifact(as: .bin)
          }
        } label: {
          Image(systemName: "square.and.arrow.up")
        }
        .menuStyle(.button)
        .buttonStyle(TekmorIconButtonStyle())
        .menuIndicator(.hidden)
        .fixedSize()
        .disabled(!workspace.canExportArtifact)
        .help(
          l10n.tr(.init("help.exportArtifact", defaultValue: "Export firmware as .hex or .bin")))

        Button(action: workspace.revealArtifact) {
          Image(systemName: "folder")
        }
        .buttonStyle(TekmorIconButtonStyle())
        .help(
          l10n.tr(
            .init(
              "help.revealFileInFinder",
              defaultValue: "Reveal \(artifact.lastPathComponent) in Finder")))
      }

      Text(artifact.lastPathComponent)
        .font(.system(size: 12 * textScale, weight: .semibold, design: .monospaced))
        .foregroundStyle(TekmorColor.textInk)
        .lineLimit(1)
        .truncationMode(.middle)
        .textSelection(.enabled)

      if let byteCount = workspace.firmwareByteCount {
        LabeledContent(
          l10n.tr(
            workspace.firmwareRAMBytes != nil && workspace.firmwareFlashBytes != nil
              ? .init("inspector.flashLoad", defaultValue: "Flash Usage")
              : .init("inspector.firmwareData", defaultValue: "Firmware Data"))
        ) {
          HStack(spacing: 5) {
            Text(workspace.formatBytes(workspace.firmwareFlashBytes ?? byteCount))
            if let delta = workspace.firmwareFlashDelta, delta != 0 {
              deltaLabel(delta)
            }
          }
        }
        .font(.system(size: 11.5 * textScale))
        .foregroundStyle(TekmorColor.textSecondary)
      }

      if let usage = workspace.lastFirmwareUsage {
        VStack(alignment: .leading, spacing: 5) {
          GeometryReader { geo in
            ZStack(alignment: .leading) {
              Capsule().fill(TekmorColor.chromeSubtle)
              Capsule()
                .fill(usage.utilization > 0.85 ? TekmorColor.warning : TekmorColor.brand)
                .frame(width: max(4, geo.size.width * usage.utilization))
            }
          }
          .frame(height: 4.5)

          HStack {
            Text(
              "\(workspace.formatBytes(usage.flashBytes)) / \(workspace.formatBytes(usage.flashCapacity))"
            )
            .font(.system(size: 11 * textScale, design: .monospaced))
            .foregroundStyle(TekmorColor.textPrimary)
            Spacer()
            Text(
              usage.utilization.formatted(
                .percent.precision(.fractionLength(1)).locale(workspace.locale))
            )
            .font(.system(size: 11 * textScale, design: .monospaced))
            .foregroundStyle(TekmorColor.textSecondary)
          }
        }
      }

      if !workspace.firmwareRanges.isEmpty {
        VStack(alignment: .leading, spacing: 5) {
          sectionTitle(l10n.tr(.init("inspector.loadAddresses", defaultValue: "Load Addresses")))
          ForEach(workspace.firmwareRanges, id: \.self) { range in
            Text(FirmwareImage.addressLabel(range))
              .font(.system(size: 11 * textScale, design: .monospaced))
              .foregroundStyle(TekmorColor.textSecondary)
              .textSelection(.enabled)
          }
        }
      }

      if let ram = workspace.firmwareRAMBytes {
        LabeledContent(
          l10n.tr(.init("inspector.staticRAM", defaultValue: "RAM (.data + .bss)"))
        ) {
          HStack(spacing: 5) {
            Text(workspace.formatBytes(ram))
            if let delta = workspace.firmwareRAMDelta, delta != 0 {
              deltaLabel(delta)
            }
          }
        }
        .font(.system(size: 11.5 * textScale))
        .foregroundStyle(TekmorColor.textSecondary)
        VStack(alignment: .leading, spacing: 5) {
          sectionTitle(l10n.tr(.init("inspector.sectionSizes", defaultValue: "ELF Sections")))
          ForEach(workspace.firmwareSections) { section in
            LabeledContent(section.name, value: workspace.formatBytes(section.bytes))
              .font(.system(size: 11 * textScale, design: .monospaced))
              .foregroundStyle(TekmorColor.textSecondary)
              .help(String(format: "0x%08llX", section.address))
          }
        }
      }

    }
    .padding(14)
  }

  private func deltaLabel(_ delta: Int) -> some View {
    Text(verbatim: "(\(workspace.formatSignedBytesDelta(delta)))")
      .font(.system(size: 10.5 * textScale, weight: .medium, design: .monospaced))
      .foregroundStyle(delta > 0 ? TekmorColor.warning : TekmorColor.success)
  }

  private func sectionTitle(_ title: String) -> some View {
    Text(title)
      .font(.system(size: 11.5 * textScale, weight: .semibold))
      .foregroundStyle(TekmorColor.textSecondary)
  }
}
