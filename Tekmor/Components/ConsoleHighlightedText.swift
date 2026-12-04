import SwiftUI
import TekmorWorkbench

struct ConsoleHighlightedText: View {
  let text: String
  let matches: [ConsoleSearchResults.Match]
  let currentMatch: ConsoleSearchResults.Match?
  var styleRuns: [ANSIStyleRun] = []

  var body: some View {
    highlightedText
      .textRenderer(MatchRenderer())
  }

  private var highlightedText: Text {
    if styleRuns.isEmpty {
      return plainHighlightedText
    }
    return ansiHighlightedText
  }

  private var plainHighlightedText: Text {
    var result = Text(verbatim: "")
    var start = text.startIndex
    for match in matches {
      let prefix = Text(verbatim: String(text[start..<match.range.lowerBound]))
      let highlight = Text(verbatim: String(text[match.range]))
        .customAttribute(MatchAttribute(isCurrent: match == currentMatch))
      result = Text("\(result)\(prefix)\(highlight)")
      start = match.range.upperBound
    }
    let suffix = Text(verbatim: String(text[start...]))
    return Text("\(result)\(suffix)")
  }

  private var ansiHighlightedText: Text {
    var styledSlices: [(range: Range<String.Index>, style: ANSIStyle)] = []
    var cursor = text.utf8.startIndex
    for run in styleRuns where run.utf8Length > 0 {
      guard cursor < text.utf8.endIndex else { break }
      let next =
        text.utf8.index(cursor, offsetBy: run.utf8Length, limitedBy: text.utf8.endIndex)
        ?? text.utf8.endIndex
      styledSlices.append((cursor..<next, run.style))
      cursor = next
    }
    if cursor < text.utf8.endIndex {
      styledSlices.append((cursor..<text.utf8.endIndex, .plain))
    }

    var result = Text(verbatim: "")
    for slice in styledSlices {
      var position = slice.range.lowerBound
      for match in matches {
        if match.range.upperBound <= slice.range.lowerBound { continue }
        if match.range.lowerBound >= slice.range.upperBound { break }
        let overlapStart = max(position, match.range.lowerBound)
        let overlapEnd = min(slice.range.upperBound, match.range.upperBound)
        if position < overlapStart {
          let piece = styledText(String(text[position..<overlapStart]), style: slice.style)
          result = Text("\(result)\(piece)")
        }
        if overlapStart < overlapEnd {
          let piece = styledText(String(text[overlapStart..<overlapEnd]), style: slice.style)
            .customAttribute(MatchAttribute(isCurrent: match == currentMatch))
          result = Text("\(result)\(piece)")
        }
        position = overlapEnd
      }
      if position < slice.range.upperBound {
        let piece = styledText(String(text[position..<slice.range.upperBound]), style: slice.style)
        result = Text("\(result)\(piece)")
      }
    }
    return result
  }

  private func styledText(_ value: String, style: ANSIStyle) -> Text {
    var piece = Text(verbatim: value)
    if let color = style.foreground?.tekmorColor {
      piece = piece.foregroundStyle(style.dim ? color.opacity(0.62) : color)
    } else if style.dim {
      piece = piece.foregroundStyle(TekmorColor.textTertiary)
    }
    if style.bold {
      piece = piece.bold()
    }
    return piece
  }

  private struct MatchAttribute: TextAttribute {
    let isCurrent: Bool
  }

  private struct MatchRenderer: TextRenderer {
    func draw(layout: Text.Layout, in context: inout GraphicsContext) {
      for line in layout {
        for run in line {
          if let match = run[MatchAttribute.self] {
            let rect = run.typographicBounds.rect
            let background = RoundedRectangle(cornerRadius: 3).path(in: rect)
            context.fill(
              background,
              with: .color(
                match.isCurrent ? TekmorColor.currentSearchMatch : TekmorColor.searchMatch))
          }
          context.draw(run)
        }
      }
    }
  }
}

extension ANSIStyle.Color {
  fileprivate var tekmorColor: Color {
    switch self {
    case .black: TekmorColor.adaptive(light: 0x334155, dark: 0x94A3B8)
    case .red: TekmorColor.adaptive(light: 0xB91C1C, dark: 0xF87171)
    case .green: TekmorColor.adaptive(light: 0x15803D, dark: 0x4ADE80)
    case .yellow: TekmorColor.adaptive(light: 0xA16207, dark: 0xFACC15)
    case .blue: TekmorColor.adaptive(light: 0x1D4ED8, dark: 0x60A5FA)
    case .magenta: TekmorColor.adaptive(light: 0x9333EA, dark: 0xC084FC)
    case .cyan: TekmorColor.adaptive(light: 0x0E7490, dark: 0x22D3EE)
    case .white: TekmorColor.adaptive(light: 0x475569, dark: 0xE2E8F0)
    case .brightBlack: TekmorColor.adaptive(light: 0x64748B, dark: 0x94A3B8)
    case .brightRed: TekmorColor.adaptive(light: 0xDC2626, dark: 0xFCA5A5)
    case .brightGreen: TekmorColor.adaptive(light: 0x16A34A, dark: 0x86EFAC)
    case .brightYellow: TekmorColor.adaptive(light: 0xB45309, dark: 0xFDE047)
    case .brightBlue: TekmorColor.adaptive(light: 0x2563EB, dark: 0x93C5FD)
    case .brightMagenta: TekmorColor.adaptive(light: 0xA855F7, dark: 0xD8B4FE)
    case .brightCyan: TekmorColor.adaptive(light: 0x0891B2, dark: 0x67E8F9)
    case .brightWhite: TekmorColor.adaptive(light: 0x0F172A, dark: 0xF8FAFC)
    }
  }
}
