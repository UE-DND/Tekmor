import Foundation
import Testing

@testable import TekmorCore

@Test func deviceMonitorStartsAndStopsCleanly() {
  let monitor = DeviceMonitor {}
  monitor.stop()
  monitor.stop()
}
