import TekmorWorkbench
import Testing

@Suite("ANSI stream parsing and console TX entries")
struct ANSITextTests {
  @Test func decodesSGRColorsBoldDimResetAndStripsControlSequences() {
    var parser = ANSIStreamParser()
    let segments = parser.parse(
      "\u{1B}[1;31mERR\u{1B}[0m \u{1B}[2;92mok\u{1B}[22;39m \u{1B}[2Kplain\u{1B}[38;5;14m!\u{1B}[m"
    )
    #expect(segments.map(\.text) == ["ERR", " ", "ok", " plain", "!"])
    #expect(segments[0].style == ANSIStyle(foreground: .red, bold: true, dim: false))
    #expect(segments[1].style == .plain)
    #expect(segments[2].style == ANSIStyle(foreground: .brightGreen, bold: false, dim: true))
    #expect(segments[3].style == .plain)
    #expect(segments[4].style == ANSIStyle(foreground: .brightCyan, bold: false, dim: false))
    #expect(parser.currentStyle == .plain)
  }

  @Test func preservesIncompleteEscapeSequencesAcrossChunks() {
    var parser = ANSIStreamParser()
    let first = parser.parse("boot \u{1B}[1;3")
    let second = parser.parse("3mWARN\u{1B}[")
    let third = parser.parse("0m done")

    #expect(first == [ANSISegment(text: "boot ", style: .plain)])
    #expect(
      second == [ANSISegment(text: "WARN", style: ANSIStyle(foreground: .yellow, bold: true))])
    #expect(third == [ANSISegment(text: " done", style: .plain)])
  }

  @Test func preservesLineBreaksAfterLoneEscape() {
    var parser = ANSIStreamParser()
    let first = parser.parse("boot\u{1B}")
    let second = parser.parse("\r\nready\u{1B}\n")

    #expect(first == [ANSISegment(text: "boot", style: .plain)])
    #expect(second == [ANSISegment(text: "\r\nready\n", style: .plain)])
  }

  @Test func consoleBufferTracksStyleRunsAndStandaloneTXEntries() {
    var buffer = ConsoleBuffer(.serial)
    var parser = ANSIStreamParser()

    for segment in parser.parse("status: \u{1B}[32mOK\u{1B}[0m") {
      buffer.append(segment.text, timestamp: "12:00:00", showTimestamp: true, style: segment.style)
    }
    #expect(buffer.lines.count == 1)
    let firstLine = buffer.lines[0]
    #expect(firstLine.text == "status: OK")
    #expect(firstLine.styleRuns.reduce(0) { $0 + $1.utf8Length } == firstLine.text.utf8.count)
    #expect(firstLine.styleRuns.count == 2)
    #expect(firstLine.styleRuns[0].style == .plain)
    #expect(firstLine.styleRuns[1].style == ANSIStyle(foreground: .green))

    // Search matches clean stripped text with no ANSI escape artifacts.
    let results = ConsoleSearchResults(lines: buffer.lines, query: "status: ok")
    #expect(results.matches.count == 1)

    // TX entry cleanly breaks away from any preceding unterminated RX line.
    buffer.appendEntry("reboot", kind: .tx, timestamp: "12:00:01", showTimestamp: true)
    buffer.append("booting...\n", timestamp: "12:00:02", showTimestamp: true)

    #expect(buffer.lines.map(\.text) == ["status: OK", "reboot", "booting..."])
    #expect(buffer.lines.map(\.kind) == [.normal, .tx, .normal])
    #expect(buffer.transcript.contains("12:00:01  TX  reboot\n"))
  }
}
