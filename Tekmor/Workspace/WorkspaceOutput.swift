import Foundation
import Observation
import TekmorCore
import TekmorWorkbench

@MainActor @Observable
final class WorkspaceOutput {
  @ObservationIgnored var logInbox = ConsoleInbox()
  @ObservationIgnored var toolLogInbox = ConsoleInbox()
  @ObservationIgnored var serialInbox = SerialInbox()

  private var buildBuffer = ConsoleBuffer(.build)
  private var toolBuffer = ConsoleBuffer(.build)
  private var serialText = ConsoleBuffer(.serial)
  private var serialHEX = ConsoleBuffer(.serial)
  @ObservationIgnored private var decoder = SerialDecoder()
  @ObservationIgnored private var ansiParser = ANSIStreamParser()
  @ObservationIgnored private var hexFormatter = SerialHEXView()
  var serialFormat = SerialFormat.text

  private var serialBuffer: ConsoleBuffer { serialFormat == .hex ? serialHEX : serialText }
  var logSearchQuery = ""
  var logShowsSearch = false
  var logOnlyIssues = false
  var serialSearchQuery = ""
  var serialShowsSearch = false
  var serialFilterEnabled = false
  private(set) var serialByteCount = 0
  private(set) var serialLineCount = 0
  private(set) var serialTXByteCount = 0
  private(set) var serialTXCount = 0

  var log: String { buildBuffer.transcript }
  var toolLog: String { toolBuffer.transcript }
  var transcript: String { serialBuffer.transcript }
  var logLines: [ConsoleBuffer.Line] { buildBuffer.lines }
  var toolLogLines: [ConsoleBuffer.Line] { toolBuffer.lines }
  var serialLines: [ConsoleBuffer.Line] { serialBuffer.lines }
  var isSerialFiltering: Bool { serialFilterEnabled && !serialSearchQuery.isEmpty }

  func filteredSerialLines(includeTimestamps: Bool) -> [ConsoleBuffer.Line] {
    guard isSerialFiltering else { return serialLines }
    let query = serialSearchQuery
    return serialLines.filter { line in
      if line.text.range(of: query, options: .caseInsensitive, locale: .current) != nil {
        return true
      }
      if includeTimestamps, let timestamp = line.timestamp,
        timestamp.range(of: query, options: .caseInsensitive, locale: .current) != nil
      {
        return true
      }
      return false
    }
  }

  var logIssueCount: Int {
    logLines.reduce(into: 0) { count, line in
      if line.kind == .error || line.kind == .warning { count += 1 }
    }
  }

  var filteredLogLines: [ConsoleBuffer.Line] {
    guard logOnlyIssues else { return logLines }
    return logLines.filter { line in
      line.kind == .error || line.kind == .warning
    }
  }

  func clearLog() {
    _ = logInbox.drain()
    buildBuffer.clear()
    logOnlyIssues = false
  }

  func clearToolLog() {
    _ = toolLogInbox.drain()
    toolBuffer.clear()
  }

  func clearSerial() {
    _ = serialInbox.drain()
    serialText.clear()
    serialHEX.clear()
    decoder = SerialDecoder()
    ansiParser.reset()
    hexFormatter = SerialHEXView()
    serialByteCount = 0
    serialLineCount = 0
    serialTXByteCount = 0
    serialTXCount = 0
    serialFilterEnabled = false
  }

  func showsSearch(for isSerial: Bool) -> Bool {
    isSerial ? serialShowsSearch : logShowsSearch
  }

  func setShowsSearch(_ visible: Bool, isSerial: Bool) {
    if isSerial {
      serialShowsSearch = visible
      if !visible {
        serialSearchQuery = ""
        serialFilterEnabled = false
      }
    } else {
      logShowsSearch = visible
      if !visible { logSearchQuery = "" }
    }
  }

  func resetSearch() {
    logSearchQuery = ""
    logShowsSearch = false
    serialSearchQuery = ""
    serialShowsSearch = false
    serialFilterEnabled = false
  }

  func flushLog(scheduled: Bool = false) {
    let batch = logInbox.drain(scheduled: scheduled)
    buildBuffer.append(batch.text, hasGap: batch.hasGap)
  }

  func appendLog(_ text: String) {
    buildBuffer.append(text)
  }

  func flushToolLog(scheduled: Bool = false) {
    let batch = toolLogInbox.drain(scheduled: scheduled)
    toolBuffer.append(batch.text, hasGap: batch.hasGap)
  }

  func appendToolLog(_ text: String) {
    toolBuffer.append(text)
  }

  func flushSerial(
    scheduled: Bool = false,
    timestamp: @autoclosure () -> String,
    showTimestamp: Bool
  ) -> Bool {
    let batch = serialInbox.drain(scheduled: scheduled)
    guard batch.byteCount > 0 else { return false }
    serialByteCount += batch.byteCount
    serialLineCount += batch.newlineCount
    if batch.hasGap {
      decoder = SerialDecoder()
      ansiParser.reset()
      hexFormatter = SerialHEXView()
    }
    let stamp = showTimestamp ? timestamp() : nil
    let decoded = decoder.append(batch.data)
    let segments = ansiParser.parse(decoded)
    if segments.isEmpty {
      if batch.hasGap {
        serialText.append("", timestamp: stamp, showTimestamp: showTimestamp, hasGap: true)
      }
    } else {
      for (index, segment) in segments.enumerated() {
        serialText.append(
          segment.text, timestamp: stamp, showTimestamp: showTimestamp,
          hasGap: index == 0 && batch.hasGap, style: segment.style)
      }
    }
    serialHEX.append(
      hexFormatter.append(batch.data), timestamp: stamp, showTimestamp: showTimestamp,
      hasGap: batch.hasGap)
    return true
  }

  func finishSerialStream() {
    let remaining = decoder.finish()
    for segment in ansiParser.parse(remaining) {
      serialText.append(segment.text, style: segment.style)
    }
    ansiParser.reset()
  }

  func appendSerialTX(
    text: String, hex: String, byteCount: Int, timestamp: String?, showTimestamp: Bool, echo: Bool
  ) {
    serialTXByteCount += byteCount
    serialTXCount += 1
    guard echo else { return }
    serialText.appendEntry(text, kind: .tx, timestamp: timestamp, showTimestamp: showTimestamp)
    serialHEX.appendEntry(hex, kind: .tx, timestamp: timestamp, showTimestamp: showTimestamp)
    hexFormatter = SerialHEXView()
  }

  func appendSerialNotice(
    _ message: String, timestamp: String? = nil, showTimestamp: Bool = false
  ) {
    serialText.appendEntry(message, kind: .info, timestamp: timestamp, showTimestamp: showTimestamp)
    serialHEX.appendEntry(message, kind: .info, timestamp: timestamp, showTimestamp: showTimestamp)
    hexFormatter = SerialHEXView()
  }
}
