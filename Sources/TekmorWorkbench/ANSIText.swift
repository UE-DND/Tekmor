import Foundation

/// Text styling attributes decoded from ANSI SGR escape sequences.
public struct ANSIStyle: Equatable, Hashable, Sendable {
  /// Standard 16-color ANSI foreground palette.
  public enum Color: Equatable, Hashable, Sendable {
    case black, red, green, yellow, blue, magenta, cyan, white
    case brightBlack, brightRed, brightGreen, brightYellow, brightBlue, brightMagenta, brightCyan
    case brightWhite
  }

  public var foreground: Color?
  public var bold: Bool
  public var dim: Bool

  /// Unstyled default text appearance.
  public static let plain = ANSIStyle()

  /// Creates an ANSI style descriptor.
  public init(foreground: Color? = nil, bold: Bool = false, dim: Bool = false) {
    self.foreground = foreground
    self.bold = bold
    self.dim = dim
  }

  /// Whether all styling attributes are at their default values.
  public var isPlain: Bool {
    self == .plain
  }
}

/// A contiguous UTF-8 byte span of a console line sharing one `ANSIStyle`.
public struct ANSIStyleRun: Equatable, Sendable {
  public let utf8Length: Int
  public let style: ANSIStyle

  /// Creates a style run covering `utf8Length` UTF-8 bytes.
  public init(utf8Length: Int, style: ANSIStyle) {
    self.utf8Length = utf8Length
    self.style = style
  }
}

/// A parsed chunk of plain text paired with its active `ANSIStyle`.
public struct ANSISegment: Equatable, Sendable {
  public let text: String
  public let style: ANSIStyle

  /// Creates a styled text segment.
  public init(text: String, style: ANSIStyle) {
    self.text = text
    self.style = style
  }
}

/// Incrementally strips CSI escape sequences and decodes ANSI SGR colors across streaming reads.
public struct ANSIStreamParser: Sendable {
  private enum State: Sendable {
    case text
    case escape
    case csi(String)
  }

  private static let maxCSILength = 64

  private var state: State = .text
  public private(set) var currentStyle = ANSIStyle.plain

  /// Creates a fresh streaming ANSI parser.
  public init() {}

  /// Resets the parser's pending escape buffer and active style.
  public mutating func reset() {
    state = .text
    currentStyle = .plain
  }

  /// Parses an incoming text chunk, buffering incomplete escape sequences for the next chunk.
  public mutating func parse(_ input: String) -> [ANSISegment] {
    guard !input.isEmpty else { return [] }
    var segments: [ANSISegment] = []
    var currentText = ""

    func flushText() {
      guard !currentText.isEmpty else { return }
      if let last = segments.last, last.style == currentStyle {
        segments[segments.count - 1] = ANSISegment(
          text: last.text + currentText, style: currentStyle)
      } else {
        segments.append(ANSISegment(text: currentText, style: currentStyle))
      }
      currentText.removeAll(keepingCapacity: true)
    }

    for scalar in input.unicodeScalars {
      switch state {
      case .text:
        if scalar.value == 0x1B {
          flushText()
          state = .escape
        } else {
          currentText.unicodeScalars.append(scalar)
        }

      case .escape:
        if scalar == "[" {
          state = .csi("")
        } else if scalar.value == 0x1B {
          state = .escape
        } else {
          state = .text
          // Preserve line breaks and other text outside the ASCII escape byte range.
          if !(0x20...0x7E).contains(scalar.value) {
            currentText.unicodeScalars.append(scalar)
          }
        }

      case .csi(var buffer):
        let value = scalar.value
        if (0x40...0x7E).contains(value) {
          if scalar == "m" {
            applySGR(buffer)
          }
          state = .text
        } else if (0x20...0x3F).contains(value), buffer.utf8.count < Self.maxCSILength {
          buffer.unicodeScalars.append(scalar)
          state = .csi(buffer)
        } else {
          // Malformed or oversized sequence: discard and resume normal text.
          state = .text
          if scalar.value == 0x1B {
            state = .escape
          } else {
            currentText.unicodeScalars.append(scalar)
          }
        }
      }
    }

    flushText()
    return segments
  }

  private mutating func applySGR(_ raw: String) {
    if raw.isEmpty {
      currentStyle = .plain
      return
    }
    let codes = raw.split(separator: ";", omittingEmptySubsequences: false).map {
      $0.isEmpty ? 0 : (Int($0) ?? -1)
    }
    var index = 0
    while index < codes.count {
      let code = codes[index]
      switch code {
      case 0:
        currentStyle = .plain
      case 1:
        currentStyle.bold = true
      case 2:
        currentStyle.dim = true
      case 22:
        currentStyle.bold = false
        currentStyle.dim = false
      case 30...37:
        currentStyle.foreground = Self.standardColor(code - 30)
      case 39:
        currentStyle.foreground = nil
      case 90...97:
        currentStyle.foreground = Self.brightColor(code - 90)
      case 38, 48:
        let isForeground = code == 38
        if index + 1 < codes.count {
          let mode = codes[index + 1]
          if mode == 5, index + 2 < codes.count {
            if isForeground {
              let paletteIndex = codes[index + 2]
              if (0...7).contains(paletteIndex) {
                currentStyle.foreground = Self.standardColor(paletteIndex)
              } else if (8...15).contains(paletteIndex) {
                currentStyle.foreground = Self.brightColor(paletteIndex - 8)
              }
            }
            index += 2
          } else if mode == 2, index + 4 < codes.count {
            index += 4
          }
        }
      default:
        break
      }
      index += 1
    }
  }

  private static func standardColor(_ offset: Int) -> ANSIStyle.Color? {
    switch offset {
    case 0: .black
    case 1: .red
    case 2: .green
    case 3: .yellow
    case 4: .blue
    case 5: .magenta
    case 6: .cyan
    case 7: .white
    default: nil
    }
  }

  private static func brightColor(_ offset: Int) -> ANSIStyle.Color? {
    switch offset {
    case 0: .brightBlack
    case 1: .brightRed
    case 2: .brightGreen
    case 3: .brightYellow
    case 4: .brightBlue
    case 5: .brightMagenta
    case 6: .brightCyan
    case 7: .brightWhite
    default: nil
    }
  }
}
