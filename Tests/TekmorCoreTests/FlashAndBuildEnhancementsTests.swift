import Foundation
import Testing

@testable import TekmorCore

@Test func flashOptionsValidateAndFormatCubeConnectionArguments() throws {
  var config = ProjectConfiguration()
  config.flashOptions = FlashOptions(
    swdMode: .underReset, swdFrequencyKHz: 480, uartBaudRate: 230400)
  try config.validate()

  var badFreq = config
  badFreq.flashOptions.swdFrequencyKHz = 1234
  #expect(throws: TekmorError.self) { try badFreq.validate() }

  var badBaud = config
  badBaud.flashOptions.uartBaudRate = 9600
  #expect(throws: TekmorError.self) { try badBaud.validate() }

  let probe1 = STLinkProbe(id: 1, label: "ST-LINK V3", serialNumber: "SN001")
  let probe2 = STLinkProbe(id: 2, label: "ST-LINK V3", serialNumber: "SN002")
  let swdURArgs = try ChipConnection.swd(probe1).arguments(
    probes: [probe1, probe2],
    programming: true,
    options: FlashOptions(swdMode: .underReset, swdFrequencyKHz: 480))
  #expect(swdURArgs == ["-c", "port=SWD", "mode=UR", "freq=480", "sn=SN001"])

  let swdNormalRead = try ChipConnection.swd(probe1).arguments(
    probes: [probe1], programming: false, options: FlashOptions())
  #expect(swdNormalRead == ["-c", "port=SWD", "mode=HOTPLUG", "sn=SN001"])

  let swdNormalWrite = try ChipConnection.swd(probe1).arguments(
    probes: [probe1], programming: true, options: FlashOptions())
  #expect(swdNormalWrite == ["-c", "port=SWD", "mode=NORMAL", "sn=SN001"])

  let port = SerialDevice(id: "/dev/cu.usbserial-1", label: "usbserial-1", registryID: 9)
  let uartArgs = try ChipConnection.uart(port).arguments(
    probes: [], reuseUART: true, options: FlashOptions(uartBaudRate: 115200))
  #expect(uartArgs == ["-c", "port=/dev/cu.usbserial-1", "br=115200", "noinit=1"])

  let dfu1 = DFUDevice(id: 10, label: "STM32 BOOTLOADER", serialNumber: "DFU_A")
  let dfu2 = DFUDevice(id: 11, label: "STM32 BOOTLOADER", serialNumber: "DFU_B")
  let dfuSingleArgs = try ChipConnection.dfu(dfu1).arguments(probes: [], dfuDevices: [dfu1])
  #expect(dfuSingleArgs == ["-c", "port=USB1", "sn=DFU_A"])

  let dfuMultiArgs = try ChipConnection.dfu(dfu1).arguments(probes: [], dfuDevices: [dfu1, dfu2])
  #expect(dfuMultiArgs == ["-c", "port=USB1", "sn=DFU_A"])

  let dfuNoSerial = DFUDevice(id: 12, label: "STM32 DFU", serialNumber: nil)
  let dfuSingleNoSerial = try ChipConnection.dfu(dfuNoSerial).arguments(
    probes: [], dfuDevices: [dfuNoSerial])
  #expect(dfuSingleNoSerial == ["-c", "port=USB1"])

  #expect(throws: TekmorError.self) {
    _ = try ChipConnection.dfu(dfuNoSerial).arguments(probes: [], dfuDevices: [dfu1, dfuNoSerial])
  }
}

@Test func deviceMonitorStartsAndStopsCleanly() {
  let monitor = DeviceMonitor {}
  monitor.stop()
  monitor.stop()
}
