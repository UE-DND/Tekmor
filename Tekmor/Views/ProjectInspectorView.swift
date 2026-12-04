import SwiftUI
import TekmorCore

struct ProjectInspectorView: View {
  let workspace: Workspace
  @Environment(\.l10n) private var l10n

  var body: some View {
    ScrollView {
      VStack(alignment: .leading, spacing: 0) {
        if workspace.project != nil {
          projectSection
          HairlineDivider()
        }
        if workspace.project != nil && workspace.configuration.cmake.configurePreset == nil {
          toolchainSection
          HairlineDivider()
        }

        if let artifact = workspace.lastArtifact {
          artifactSection(artifact)
        } else {
          VStack(alignment: .leading, spacing: 6) {
            sectionTitle(
              l10n.tr(.init("inspector.recentArtifact", defaultValue: "Latest Firmware Artifact")))
            Text(
              l10n.tr(
                .init(
                  "inspector.firmwareEmpty",
                  defaultValue: "Firmware details appear here after building or choosing a file."))
            )
            .font(.system(size: 11.5))
            .foregroundStyle(TekmorColor.textSecondary)
          }
          .frame(maxWidth: .infinity, alignment: .leading)
          .padding(14)
        }
      }
    }
    .background(TekmorColor.chromeBackground)
  }

  private var projectSection: some View {
    VStack(alignment: .leading, spacing: 10) {
      sectionTitle(l10n.tr(.init("inspector.projectSettings", defaultValue: "Project Settings")))
      VStack(alignment: .leading, spacing: 5) {
        TextField(
          l10n.tr(
            .init(
              "inspector.expectedMCUPrompt",
              defaultValue: "Expected STM32 MCU (e.g. STM32F407VG)")),
          text: Binding(
            get: { workspace.expectedMCUDraft }, set: workspace.setExpectedMCUDraft)
        )
        .font(.system(size: 11.5))
        .disabled(!workspace.canStartAction)

        if let issue = workspace.expectedMCUIssue {
          Text(issue)
            .font(.system(size: 10.5))
            .foregroundStyle(TekmorColor.warning)
        } else if let detected = workspace.detectedSingleMCUModel,
          detected != workspace.configuration.mcu
        {
          Button {
            workspace.setExpectedMCUDraft(detected)
          } label: {
            Text(
              l10n.tr(
                .init("inspector.useDetectedMCU", defaultValue: "Use detected \(detected)")))
          }
          .buttonStyle(TekmorFlatActionButtonStyle(tint: TekmorColor.brand, compact: true))
          .disabled(!workspace.canStartAction)
        }
      }
      if let generator = workspace.buildGenerator {
        LabeledContent(
          l10n.tr(.init("inspector.generator", defaultValue: "Generator")), value: generator
        )
        .font(.system(size: 11.5))
        .foregroundStyle(TekmorColor.textSecondary)
      }
      if let description = workspace.buildToolsDescription {
        Text(description)
          .font(.system(size: 11, design: .monospaced))
          .foregroundStyle(TekmorColor.textSecondary)
          .textSelection(.enabled)
      }
    }
    .padding(14)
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
          .font(.system(size: 11.5))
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
          l10n.tr(.init("inspector.recentArtifact", defaultValue: "Latest Firmware Artifact")))
        Spacer()
        Menu {
          Button(l10n.tr(.init("action.exportHEX", defaultValue: "Export as Intel HEX (.hex)…"))) {
            workspace.exportArtifact(as: .hex)
          }
          Button(l10n.tr(.init("action.exportBIN", defaultValue: "Export as Raw Binary (.bin)…"))) {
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
        .font(.system(size: 12, weight: .semibold, design: .monospaced))
        .foregroundStyle(TekmorColor.textInk)
        .lineLimit(1)
        .truncationMode(.middle)
        .textSelection(.enabled)

      if let byteCount = workspace.firmwareByteCount {
        LabeledContent(
          l10n.tr(
            workspace.firmwareRAMBytes != nil && workspace.firmwareFlashBytes != nil
              ? .init("inspector.flashLoad", defaultValue: "Flash Load")
              : .init("inspector.firmwareData", defaultValue: "Firmware Data"))
        ) {
          HStack(spacing: 5) {
            Text(workspace.formatBytes(workspace.firmwareFlashBytes ?? byteCount))
            if let delta = workspace.firmwareFlashDelta, delta != 0 {
              deltaLabel(delta)
            }
          }
        }
        .font(.system(size: 11.5))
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
            .font(.system(size: 11, design: .monospaced))
            .foregroundStyle(TekmorColor.textPrimary)
            Spacer()
            Text(
              usage.utilization.formatted(
                .percent.precision(.fractionLength(1)).locale(workspace.locale))
            )
            .font(.system(size: 11, design: .monospaced))
            .foregroundStyle(TekmorColor.textSecondary)
          }
        }
      }

      if !workspace.firmwareRanges.isEmpty {
        VStack(alignment: .leading, spacing: 5) {
          sectionTitle(l10n.tr(.init("inspector.loadAddresses", defaultValue: "Load Addresses")))
          ForEach(workspace.firmwareRanges, id: \.self) { range in
            Text(FirmwareImage.addressLabel(range))
              .font(.system(size: 11, design: .monospaced))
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
        .font(.system(size: 11.5))
        .foregroundStyle(TekmorColor.textSecondary)
        VStack(alignment: .leading, spacing: 5) {
          sectionTitle(l10n.tr(.init("inspector.sectionSizes", defaultValue: "ELF Sections")))
          ForEach(workspace.firmwareSections) { section in
            LabeledContent(section.name, value: workspace.formatBytes(section.bytes))
              .font(.system(size: 11, design: .monospaced))
              .foregroundStyle(TekmorColor.textSecondary)
              .help(String(format: "0x%08llX", section.address))
          }
        }
      }

    }
    .padding(14)
  }

  private func deltaLabel(_ delta: Int) -> some View {
    Text("(\(workspace.formatSignedBytesDelta(delta)))")
      .font(.system(size: 10.5, weight: .medium, design: .monospaced))
      .foregroundStyle(delta > 0 ? TekmorColor.warning : TekmorColor.success)
  }

  private func sectionTitle(_ title: String) -> some View {
    Text(title)
      .font(.system(size: 11.5, weight: .semibold))
      .foregroundStyle(TekmorColor.textSecondary)
  }
}
