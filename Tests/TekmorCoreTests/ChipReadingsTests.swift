import Foundation
import Testing

@testable import TekmorCore

@Test func chipReadsRetryAfterToolInstallAndReplug() {
  var readings = ChipReadings()
  let firstMount: UInt64 = 1
  let secondMount: UInt64 = 2
  #expect(readings.shouldRead(firstMount, toolsReady: false))
  readings[firstMount] = .needsTool("Missing Programmer bundle")
  #expect(!readings.shouldRead(firstMount, toolsReady: false))
  #expect(readings.shouldRead(firstMount, toolsReady: true))
  readings[firstMount] = .reading
  #expect(!readings.shouldRead(firstMount, toolsReady: true))
  readings[firstMount] = .failed("Busy")
  #expect(!readings.shouldRead(firstMount, toolsReady: true))
  readings.retainConnections([secondMount])
  #expect(readings[firstMount] == nil)
  #expect(readings.shouldRead(secondMount, toolsReady: true))
}
