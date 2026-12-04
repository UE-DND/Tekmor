import AppKit
import SwiftUI
import TekmorCore

struct SerialComposer: View {
  @Bindable var workspace: Workspace
  @State private var showingSnippets = false
  @Environment(\.l10n) private var l10n

  var body: some View {
    ViewThatFits(in: .horizontal) {
      HStack(spacing: 6) {
        receiveFormat
        sendFormat
        lineEnding
        snippetsButton
        commandField
        sendButton
      }
      VStack(spacing: 4) {
        HStack(spacing: 6) {
          receiveFormat
          snippetsButton
          Spacer(minLength: 0)
          sendFormat
          lineEnding
        }
        HStack(spacing: 6) {
          commandField
          sendButton
        }
      }
    }
    .controlSize(.small)
    .padding(.horizontal, 8)
    .padding(.vertical, 5)
    .background(TekmorColor.chromeBackground)
  }

  private var receiveFormat: some View {
    let title = l10n.tr(.init("serial.receiveFormat", defaultValue: "Receive Format"))
    return Menu {
      Picker(
        title,
        selection: Binding(
          get: { workspace.output.serialFormat },
          set: {
            workspace.selectConsolePane(.serial)
            workspace.setSerialReceiveFormat($0)
          }
        )
      ) {
        formatOptions
      }
    } label: {
      Text(verbatim: workspace.output.serialFormat == .hex ? "RX HEX" : "RX")
    }
    .fixedSize()
    .help(title)
    .accessibilityLabel(title)
  }

  private var sendFormat: some View {
    let title = l10n.tr(.init("serial.sendFormat", defaultValue: "Send Format"))
    return Picker(title, selection: $workspace.serialCommand.format) {
      formatOptions
    }
    .labelsHidden()
    .fixedSize()
    .help(title)
  }

  private var formatOptions: some View {
    Group {
      Text(l10n.tr(.init("serial.format.text", defaultValue: "Text"))).tag(SerialFormat.text)
      Text(verbatim: "HEX").tag(SerialFormat.hex)
    }
  }

  private var lineEnding: some View {
    let title = l10n.tr(.init("serial.lineEnding", defaultValue: "Line Ending"))
    return Picker(title, selection: $workspace.serialCommand.lineEnding) {
      Text(l10n.tr(.init("serial.lineEnding.none", defaultValue: "None"))).tag(
        SerialLineEnding.none)
      Text(SerialLineEnding.lf.rawValue).tag(SerialLineEnding.lf)
      Text(SerialLineEnding.cr.rawValue).tag(SerialLineEnding.cr)
      Text(SerialLineEnding.crlf.rawValue).tag(SerialLineEnding.crlf)
    }
    .labelsHidden()
    .fixedSize()
    .help(title)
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
      onFocus: { workspace.selectConsolePane(.serial) },
      onRecall: workspace.recallSerialCommand(previous:),
      onSend: workspace.sendSerialCommand
    )
    .frame(minWidth: 100, minHeight: 22)
  }

  private var sendButton: some View {
    Button(action: workspace.sendSerialCommand) {
      Label(
        l10n.tr(.init("serial.send", defaultValue: "Send")), systemImage: "paperplane")
    }
    .disabled(!workspace.canSendSerial)
    .fixedSize()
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
            Text(l10n.tr(.init("serial.format.text", defaultValue: "Text"))).tag(SerialFormat.text)
            Text(verbatim: "HEX").tag(SerialFormat.hex)
          }
          .labelsHidden()
          .fixedSize()

          Picker(
            l10n.tr(.init("serial.lineEnding", defaultValue: "Line Ending")),
            selection: $command.lineEnding
          ) {
            Text(l10n.tr(.init("serial.lineEnding.none", defaultValue: "None"))).tag(
              SerialLineEnding.none)
            Text(SerialLineEnding.lf.rawValue).tag(SerialLineEnding.lf)
            Text(SerialLineEnding.cr.rawValue).tag(SerialLineEnding.cr)
            Text(SerialLineEnding.crlf.rawValue).tag(SerialLineEnding.crlf)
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
  let onFocus: () -> Void
  let onRecall: (Bool) -> Void
  let onSend: () -> Void

  func makeNSView(context: Context) -> NSTextField {
    let field = NSTextField(string: input)
    field.delegate = context.coordinator
    field.controlSize = .small
    field.font = .monospacedSystemFont(ofSize: 11, weight: .regular)
    field.usesSingleLineMode = true
    field.lineBreakMode = .byClipping
    field.setContentHuggingPriority(.defaultLow, for: .horizontal)
    return field
  }

  func updateNSView(_ field: NSTextField, context: Context) {
    context.coordinator.parent = self
    field.placeholderString = placeholder
    field.setAccessibilityLabel(placeholder)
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
