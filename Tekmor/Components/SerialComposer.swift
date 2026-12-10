import AppKit
import SwiftUI
import TekmorCore

struct SerialComposer: View {
  private static let spacing: CGFloat = 6
  private static let horizontalInset: CGFloat = 10

  @Bindable var workspace: Workspace
  @State private var showingSnippets = false
  @State private var showingSendOptions = false
  @Environment(\.l10n) private var l10n
  @Environment(\.workbenchTextScale) private var textScale

  static func minimumWidth(at textScale: CGFloat) -> CGFloat {
    inputWidth(at: textScale) + 2
      * (TekmorIconButtonStyle.dimension(at: textScale) + spacing + horizontalInset)
  }

  private static func inputWidth(at textScale: CGFloat) -> CGFloat { 100 * textScale }

  var body: some View {
    HStack(spacing: Self.spacing) {
      ViewThatFits(in: .horizontal) {
        HStack(spacing: Self.spacing) {
          sendFormat
          lineEnding
          snippetsButton
        }
        .fixedSize()
        sendOptionsButton
      }
      commandField
      sendButton
    }
    .padding(.horizontal, Self.horizontalInset)
    .padding(.vertical, 6)
    .background(TekmorColor.workspaceBackground)
  }

  private var sendOptionsButton: some View {
    let title = l10n.tr(.init("serial.sendOptions", defaultValue: "Send Options"))
    return Button {
      workspace.selectConsolePane(.serial)
      showingSendOptions = true
    } label: {
      Label(title, systemImage: "slider.horizontal.3")
    }
    .labelStyle(.iconOnly)
    .buttonStyle(TekmorIconButtonStyle(active: showingSendOptions))
    .help(title)
    .popover(isPresented: $showingSendOptions, arrowEdge: .top) {
      VStack(alignment: .leading, spacing: 0) {
        HStack(spacing: Self.spacing) {
          sendFormat
          lineEnding
        }
        .padding(12)
        HairlineDivider()
        SerialSnippetsPopover(workspace: workspace)
      }
    }
  }

  private var sendFormat: some View {
    let title = l10n.tr(.init("serial.sendFormat", defaultValue: "Send Format"))
    let format = workspace.serialCommand.format
    return SerialOptionMenu(
      title: title,
      options: SerialFormat.allCases,
      selection: format,
      optionTitle: { $0.title(using: l10n) },
      onSelect: {
        workspace.selectConsolePane(.serial)
        workspace.serialCommand.format = $0
      },
      trigger: InlineMenuTrigger(
        label: l10n.tr(.init("serial.sendFormatLabel", defaultValue: "TX")),
        value: format.title(using: l10n),
        valueColor: TekmorColor.textPrimary,
        monospaced: format == .hex,
        accessibilityTitle: title
      )
    )
  }

  private var lineEnding: some View {
    let title = l10n.tr(.init("serial.lineEnding", defaultValue: "Line Ending"))
    let ending = workspace.serialCommand.lineEnding
    return SerialOptionMenu(
      title: title,
      options: SerialLineEnding.allCases,
      selection: ending,
      optionTitle: { $0.title(using: l10n) },
      onSelect: {
        workspace.selectConsolePane(.serial)
        workspace.serialCommand.lineEnding = $0
      },
      trigger: InlineMenuTrigger(
        label: nil,
        value: ending.title(using: l10n),
        valueColor: TekmorColor.textPrimary,
        leadingIcon: "return",
        monospaced: ending != .none,
        accessibilityTitle: title
      )
    )
  }

  private var snippetsButton: some View {
    let title = l10n.tr(.init("serial.snippets.title", defaultValue: "Quick Commands"))
    return Button {
      workspace.selectConsolePane(.serial)
      showingSnippets.toggle()
    } label: {
      Image(systemName: workspace.serialSnippets.isEmpty ? "bookmark" : "bookmark.fill")
    }
    .buttonStyle(TekmorIconButtonStyle(active: showingSnippets))
    .accessibilityLabel(title)
    .help(title)
    .popover(isPresented: $showingSnippets, arrowEdge: .top) {
      SerialSnippetsPopover(workspace: workspace)
    }
  }

  private var commandField: some View {
    SerialCommandField(
      input: $workspace.serialCommand.input,
      placeholder: l10n.tr(
        workspace.serialCommand.format == .hex
          ? .init("serial.command.hex", defaultValue: "HEX bytes, e.g. 01 02 FF")
          : .init("serial.command.text", defaultValue: "Enter a serial command")),
      textScale: textScale,
      onFocus: { workspace.selectConsolePane(.serial) },
      onRecall: workspace.recallSerialCommand(previous:),
      onSend: workspace.sendSerialCommand
    )
    .frame(minWidth: Self.inputWidth(at: textScale), minHeight: max(22, 16 * textScale + 6))
  }

  private var sendButton: some View {
    let button = Button(
      l10n.tr(.init("serial.send", defaultValue: "Send")),
      systemImage: workspace.canSendSerial ? "paperplane.fill" : "paperplane",
      action: workspace.sendSerialCommand)
    return ViewThatFits(in: .horizontal) {
      button
        .buttonStyle(
          TekmorFlatActionButtonStyle(
            tint: TekmorColor.brand, active: workspace.canSendSerial, activeTint: TekmorColor.brand,
            activeFill: TekmorColor.brandTintSubtle, compact: true)
        )
        .fixedSize()
      button
        .labelStyle(.iconOnly)
        .buttonStyle(TekmorIconButtonStyle(tint: TekmorColor.brand))
        .fixedSize()
    }
    .disabled(!workspace.canSendSerial)
    .help(sendHelp)
  }

  private var sendHelp: String {
    if !workspace.serialConnected {
      return l10n.tr(
        .init("serial.sendHelpDisconnected", defaultValue: "Start listening to send commands"))
    }
    if !workspace.canSendSerial {
      return l10n.tr(
        .init(
          "serial.sendHelpEmpty", defaultValue: "Enter a command or select a line ending to send"))
    }
    return l10n.tr(.init("serial.sendHelpReady", defaultValue: "Send command (Return)"))
  }
}

private struct SerialOptionMenu<Option: Equatable>: View {
  let title: String
  let options: [Option]
  let selection: Option
  let optionTitle: (Option) -> String
  let onSelect: (Option) -> Void
  let trigger: InlineMenuTrigger
  @State private var anchor = Anchor()

  var body: some View {
    Button {
      showMenu()
    } label: {
      trigger
    }
    .buttonStyle(.plain)
    .fixedSize()
    .background { AnchorView(anchor: anchor).allowsHitTesting(false) }
    .accessibilityLabel(title)
    .accessibilityValue(optionTitle(selection))
    .help(title)
  }

  private func showMenu() {
    guard let view = anchor.view, view.window != nil else { return }
    let menu = NSMenu(title: title)
    menu.addItem(.sectionHeader(title: title))
    let target = SelectionAction { onSelect(options[$0]) }
    for (index, option) in options.enumerated() {
      let item = NSMenuItem(
        title: optionTitle(option), action: #selector(SelectionAction.select(_:)), keyEquivalent: ""
      )
      item.target = target
      item.tag = index
      item.state = option == selection ? .on : .off
      menu.addItem(item)
    }

    // AppKit anchors the top of the menu, so offset it by the menu's height.
    let height = menu.size.height
    let top = view.isFlipped ? view.bounds.minY - height : view.bounds.maxY + height
    _ = withExtendedLifetime(target) {
      menu.popUp(positioning: nil, at: NSPoint(x: view.bounds.minX, y: top), in: view)
    }
  }

  private final class Anchor {
    weak var view: NSView?
  }

  private struct AnchorView: NSViewRepresentable {
    let anchor: Anchor

    func makeNSView(context: Context) -> NSView {
      let view = NSView()
      anchor.view = view
      return view
    }

    func updateNSView(_ view: NSView, context: Context) {}
  }
}

@MainActor
private final class SelectionAction: NSObject {
  private let onSelect: (Int) -> Void

  init(onSelect: @escaping (Int) -> Void) {
    self.onSelect = onSelect
  }

  @objc func select(_ item: NSMenuItem) {
    onSelect(item.tag)
  }
}

private struct SerialSnippetsPopover: View {
  let workspace: Workspace
  @State private var name = ""
  @State private var command = SerialCommand()
  @Environment(\.l10n) private var l10n

  private var canSave: Bool {
    (try? command.payload()) != nil
  }

  var body: some View {
    VStack(alignment: .leading, spacing: 10) {
      HStack {
        Text(l10n.tr(.init("serial.snippets.title", defaultValue: "Quick Commands")))
          .font(.system(size: 12.5, weight: .semibold))
          .foregroundStyle(TekmorColor.textInk)
        if !workspace.serialSnippets.isEmpty {
          Text(verbatim: "\(workspace.serialSnippets.count)")
            .font(.system(size: 11, design: .monospaced))
            .foregroundStyle(TekmorColor.textTertiary)
        }
        Spacer()
      }

      if workspace.serialSnippets.isEmpty {
        Text(
          l10n.tr(
            .init(
              "serial.snippets.empty",
              defaultValue: "Save frequent commands for one-click sending."))
        )
        .font(.system(size: 11.5))
        .foregroundStyle(TekmorColor.textSecondary)
        .padding(.vertical, 6)
      } else {
        ScrollView {
          VStack(spacing: 4) {
            ForEach(workspace.serialSnippets) { snippet in
              snippetRow(snippet)
            }
          }
        }
        .frame(maxHeight: 200)
      }

      HairlineDivider()

      VStack(alignment: .leading, spacing: 6) {
        HStack(spacing: 6) {
          TextField(
            l10n.tr(.init("serial.snippets.namePlaceholder", defaultValue: "Label (optional)")),
            text: $name
          )
          .textFieldStyle(.roundedBorder)

          Picker(
            l10n.tr(.init("serial.sendFormat", defaultValue: "Send Format")),
            selection: $command.format
          ) {
            ForEach(SerialFormat.allCases) { option in
              Text(option.title(using: l10n)).tag(option)
            }
          }
          .labelsHidden()
          .fixedSize()

          Picker(
            l10n.tr(.init("serial.lineEnding", defaultValue: "Line Ending")),
            selection: $command.lineEnding
          ) {
            ForEach(SerialLineEnding.allCases) { option in
              Text(option.title(using: l10n)).tag(option)
            }
          }
          .labelsHidden()
          .fixedSize()
        }

        HStack(spacing: 6) {
          TextField(
            l10n.tr(
              command.format == .hex
                ? .init("serial.command.hex", defaultValue: "HEX bytes, e.g. 01 02 FF")
                : .init("serial.command.text", defaultValue: "Enter a serial command")),
            text: $command.input
          )
          .textFieldStyle(.roundedBorder)
          .font(.system(size: 11.5, design: .monospaced))
          .onSubmit { saveSnippet() }

          Button(l10n.tr(.init("serial.snippets.save", defaultValue: "Save"))) {
            saveSnippet()
          }
          .disabled(!canSave)
        }
      }
      .controlSize(.small)
    }
    .padding(12)
    .frame(width: 360)
    .onAppear {
      command = workspace.serialCommand
    }
  }

  private func snippetRow(_ snippet: SerialSnippet) -> some View {
    HStack(spacing: 6) {
      Button {
        workspace.loadSerialSnippet(snippet)
      } label: {
        VStack(alignment: .leading, spacing: 1) {
          Text(snippet.name)
            .font(.system(size: 12, weight: .medium))
            .foregroundStyle(TekmorColor.textInk)
            .lineLimit(1)
          Text(snippetSummary(snippet.command))
            .font(.system(size: 10.5, design: .monospaced))
            .foregroundStyle(TekmorColor.textSecondary)
            .lineLimit(1)
            .truncationMode(.tail)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .contentShape(Rectangle())
      }
      .buttonStyle(.plain)
      .help(
        l10n.tr(.init("serial.snippets.fillHelp", defaultValue: "Load command into input field")))

      Button {
        workspace.sendSerialSnippet(snippet)
      } label: {
        Image(systemName: "paperplane")
      }
      .buttonStyle(TekmorIconButtonStyle(tint: TekmorColor.brand))
      .disabled(!workspace.serialConnected || workspace.sendingSerial)
      .help(l10n.tr(.init("serial.send", defaultValue: "Send")))

      Button {
        workspace.removeSerialSnippet(snippet.id)
      } label: {
        Image(systemName: "trash")
      }
      .buttonStyle(TekmorIconButtonStyle())
      .help(l10n.tr(.init("serial.snippets.delete", defaultValue: "Delete quick command")))
    }
    .padding(.horizontal, 6)
    .padding(.vertical, 4)
    .background(
      TekmorColor.hoverFill,
      in: RoundedRectangle(cornerRadius: TekmorRadius.control, style: .continuous))
  }

  private func snippetSummary(_ cmd: SerialCommand) -> String {
    var parts: [String] = []
    if cmd.format == .hex { parts.append("HEX") }
    if !cmd.input.isEmpty { parts.append(cmd.input) }
    if cmd.lineEnding != .none { parts.append(cmd.lineEnding.rawValue) }
    return parts.joined(separator: " · ")
  }

  private func saveSnippet() {
    guard canSave else { return }
    workspace.addSerialSnippet(name: name, command: command)
    name = ""
    command.input = ""
  }
}

private struct SerialCommandField: NSViewRepresentable {
  @Binding var input: String
  let placeholder: String
  let textScale: CGFloat
  let onFocus: () -> Void
  let onRecall: (Bool) -> Void
  let onSend: () -> Void

  private var font: NSFont {
    .monospacedSystemFont(ofSize: 11.5 * textScale, weight: .regular)
  }

  func makeNSView(context: Context) -> NSTextField {
    let field = NSTextField(string: input)
    field.delegate = context.coordinator
    field.controlSize = .small
    field.font = font
    field.usesSingleLineMode = true
    field.lineBreakMode = .byClipping
    field.setContentHuggingPriority(.defaultLow, for: .horizontal)
    return field
  }

  func updateNSView(_ field: NSTextField, context: Context) {
    context.coordinator.parent = self
    field.placeholderString = placeholder
    field.setAccessibilityLabel(placeholder)
    let font = self.font
    if field.font != font { field.font = font }
    if let editor = field.currentEditor() {
      if editor.string != input {
        editor.string = input
        editor.selectedRange = NSRange(location: input.utf16.count, length: 0)
      }
    } else if field.stringValue != input {
      field.stringValue = input
    }
  }

  func makeCoordinator() -> Coordinator { Coordinator(self) }

  @MainActor
  final class Coordinator: NSObject, NSTextFieldDelegate {
    var parent: SerialCommandField

    init(_ parent: SerialCommandField) {
      self.parent = parent
    }

    func controlTextDidBeginEditing(_ notification: Notification) {
      parent.onFocus()
    }

    func controlTextDidChange(_ notification: Notification) {
      guard let field = notification.object as? NSTextField else { return }
      parent.input = field.currentEditor()?.string ?? field.stringValue
    }

    func control(
      _ control: NSControl, textView: NSTextView, doCommandBy command: Selector
    ) -> Bool {
      guard !textView.hasMarkedText() else { return false }
      switch command {
      case #selector(NSResponder.moveUp(_:)): parent.onRecall(true)
      case #selector(NSResponder.moveDown(_:)): parent.onRecall(false)
      case #selector(NSResponder.insertNewline(_:)): parent.onSend()
      default: return false
      }
      return true
    }
  }
}

extension SerialFormat {
  fileprivate func title(using l10n: AppL10n) -> String {
    switch self {
    case .text: l10n.tr(.init("serial.format.text", defaultValue: "Text"))
    case .hex: "HEX"
    }
  }
}

extension SerialLineEnding {
  fileprivate func title(using l10n: AppL10n) -> String {
    self == .none ? l10n.tr(.init("serial.lineEnding.none", defaultValue: "None")) : rawValue
  }
}
