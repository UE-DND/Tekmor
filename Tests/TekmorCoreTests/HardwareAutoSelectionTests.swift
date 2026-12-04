import Testing

@testable import TekmorCore

private func usbSerial(_ id: String, registryID: UInt64) -> SerialDevice {
  SerialDevice(
    id: id, label: id.split(separator: "/").last.map(String.init) ?? id, registryID: registryID,
    isUSB: true)
}

private func nonUSBSerial(_ id: String, registryID: UInt64) -> SerialDevice {
  SerialDevice(
    id: id, label: id.split(separator: "/").last.map(String.init) ?? id, registryID: registryID,
    isUSB: false)
}

private func stlink(_ id: UInt64, serial: String? = "066EFF1234") -> STLinkProbe {
  STLinkProbe(id: id, label: "STM32 STLink", serialNumber: serial)
}

@Test func preservesSavedConfigurationWhenNoHardwareIsConnected() {
  var selector = HardwareAutoSelection()
  let initial = HardwareAutoSelection.State(
    flashMethod: .swd, monitorPort: "/dev/cu.usbserial-old", flashPort: "/dev/cu.usbserial-old",
    selectedProbeID: nil)

  let resolved = selector.resolve(state: initial, devices: [], probes: [])
  #expect(resolved == initial)
}

@Test func ignoresNonUSBSerialPortsDuringAutomaticSelection() {
  var selector = HardwareAutoSelection()
  let bluetooth = nonUSBSerial("/dev/cu.Headphones", registryID: 1)
  let initial = HardwareAutoSelection.State(
    flashMethod: .swd, monitorPort: nil, flashPort: nil, selectedProbeID: nil)

  let onlyBluetooth = selector.resolve(state: initial, devices: [bluetooth], probes: [])
  #expect(onlyBluetooth == initial)

  let ch340 = usbSerial("/dev/cu.usbserial-3110", registryID: 2)
  let withUSB = selector.resolve(state: onlyBluetooth, devices: [bluetooth, ch340], probes: [])
  #expect(withUSB.flashMethod == .uart)
  #expect(withUSB.monitorPort == ch340.id)
  #expect(withUSB.flashPort == ch340.id)
}

@Test func replacesStaleSavedPortWithSoleUSBSerialAndSelectsUART() {
  var selector = HardwareAutoSelection()
  let ch340 = usbSerial("/dev/cu.usbserial-3110", registryID: 10)
  let initial = HardwareAutoSelection.State(
    flashMethod: .swd, monitorPort: "/dev/cu.usbserial-1410", flashPort: "/dev/cu.usbserial-1410",
    selectedProbeID: nil)

  let resolved = selector.resolve(state: initial, devices: [ch340], probes: [])
  #expect(resolved.flashMethod == .uart)
  #expect(resolved.monitorPort == ch340.id)
  #expect(resolved.flashPort == ch340.id)
  #expect(resolved.selectedProbeID == nil)
}

@Test func prefersSWDWhenSTLinkAndSerialCoexistAndSetsMonitorPort() {
  var selector = HardwareAutoSelection()
  let probe = stlink(100)
  let vcp = usbSerial("/dev/cu.usbmodem14203", registryID: 101)
  let initial = HardwareAutoSelection.State(
    flashMethod: .uart, monitorPort: "/dev/cu.usbserial-old", flashPort: "/dev/cu.usbserial-old",
    selectedProbeID: nil)

  let resolved = selector.resolve(state: initial, devices: [vcp], probes: [probe])
  #expect(resolved.flashMethod == .swd)
  #expect(resolved.selectedProbeID == probe.id)
  #expect(resolved.monitorPort == vcp.id)
  #expect(resolved.flashPort == vcp.id)
}

@Test func switchesFromUARTToSWDOnStaggeredNucleoEnumeration() {
  var selector = HardwareAutoSelection()
  let vcp = usbSerial("/dev/cu.usbmodem14203", registryID: 101)
  let probe = stlink(100)
  let empty = HardwareAutoSelection.State(
    flashMethod: .uart, monitorPort: nil, flashPort: nil, selectedProbeID: nil)

  let afterEmpty = selector.resolve(state: empty, devices: [], probes: [])
  let afterVCP = selector.resolve(state: afterEmpty, devices: [vcp], probes: [])
  #expect(afterVCP.flashMethod == .uart)
  #expect(afterVCP.monitorPort == vcp.id)
  #expect(afterVCP.flashPort == vcp.id)

  let afterProbe = selector.resolve(state: afterVCP, devices: [vcp], probes: [probe])
  #expect(afterProbe.flashMethod == .swd)
  #expect(afterProbe.selectedProbeID == probe.id)
  #expect(afterProbe.monitorPort == vcp.id)
  #expect(afterProbe.flashPort == vcp.id)
}

@Test func doesNotGuessAmongMultipleUSBSerialPortsAtLaunchButFollowsNewAttachmentOrNarrowing() {
  var selector = HardwareAutoSelection()
  let first = usbSerial("/dev/cu.usbserial-100", registryID: 1)
  let second = usbSerial("/dev/cu.usbserial-200", registryID: 2)
  let third = usbSerial("/dev/cu.usbserial-300", registryID: 3)
  let initial = HardwareAutoSelection.State(
    flashMethod: .swd, monitorPort: "/dev/cu.usbserial-old", flashPort: "/dev/cu.usbserial-old",
    selectedProbeID: nil)

  let atLaunch = selector.resolve(state: initial, devices: [first, second], probes: [])
  #expect(atLaunch.flashMethod == .uart)
  #expect(atLaunch.monitorPort == "/dev/cu.usbserial-old")
  #expect(atLaunch.flashPort == "/dev/cu.usbserial-old")

  // Plugging in a single new USB serial device resolves the ambiguity.
  let afterThird = selector.resolve(state: atLaunch, devices: [first, second, third], probes: [])
  #expect(afterThird.monitorPort == third.id)
  #expect(afterThird.flashPort == third.id)

  // Reset and verify narrowing from 2 ports to 1 when unselected picks the remaining port.
  var narrowSelector = HardwareAutoSelection()
  let unresolved = narrowSelector.resolve(
    state: HardwareAutoSelection.State(
      flashMethod: .uart, monitorPort: nil, flashPort: nil, selectedProbeID: nil),
    devices: [first, second], probes: [])
  #expect(unresolved.monitorPort == nil)

  let narrowed = narrowSelector.resolve(state: unresolved, devices: [first], probes: [])
  #expect(narrowed.monitorPort == first.id)
  #expect(narrowed.flashPort == first.id)
}

@Test func doesNotGuessWhenTwoNewUSBSerialPortsAppearSimultaneously() {
  var selector = HardwareAutoSelection()
  let first = usbSerial("/dev/cu.usbserial-100", registryID: 1)
  let second = usbSerial("/dev/cu.usbserial-200", registryID: 2)
  let initial = HardwareAutoSelection.State(
    flashMethod: .uart, monitorPort: nil, flashPort: nil, selectedProbeID: nil)

  let empty = selector.resolve(state: initial, devices: [], probes: [])
  let both = selector.resolve(state: empty, devices: [first, second], probes: [])
  #expect(both.monitorPort == nil)
  #expect(both.flashPort == nil)
}

@Test func protectsBystanderPortWhenActiveSerialPortDisconnects() {
  var selector = HardwareAutoSelection()
  let first = usbSerial("/dev/cu.usbserial-100", registryID: 1)
  let second = usbSerial("/dev/cu.usbserial-200", registryID: 2)
  let active = HardwareAutoSelection.State(
    flashMethod: .uart, monitorPort: first.id, flashPort: first.id, selectedProbeID: nil)

  let connected = selector.resolve(state: active, devices: [first, second], probes: [])
  #expect(connected.monitorPort == first.id)
  #expect(connected.flashPort == first.id)

  // Unplugging first while second was already plugged in must not jump to bystander second.
  let disconnected = selector.resolve(state: connected, devices: [second], probes: [])
  #expect(disconnected.monitorPort == first.id)
  #expect(disconnected.flashPort == first.id)

  // Subsequent polls with unchanged hardware still refuse to hijack bystander second.
  let nextPoll = selector.resolve(state: disconnected, devices: [second], probes: [])
  #expect(nextPoll.monitorPort == first.id)
  #expect(nextPoll.flashPort == first.id)

  // Plugging in a newly enumerated port resolves cleanly.
  let replugged = usbSerial("/dev/cu.usbserial-101", registryID: 3)
  let recovered = selector.resolve(state: nextPoll, devices: [second, replugged], probes: [])
  #expect(recovered.monitorPort == replugged.id)
  #expect(recovered.flashPort == replugged.id)
}

@Test func respectsManualNoPortSelectionUntilNewUSBDeviceConnects() {
  var selector = HardwareAutoSelection()
  let first = usbSerial("/dev/cu.usbserial-100", registryID: 1)
  let initial = selector.resolve(
    state: HardwareAutoSelection.State(
      flashMethod: .uart, monitorPort: nil, flashPort: nil, selectedProbeID: nil),
    devices: [first], probes: [])
  #expect(initial.monitorPort == first.id)
  #expect(initial.flashPort == first.id)

  var cleared = initial
  cleared.monitorPort = nil
  cleared.flashPort = nil
  selector.recordManualMonitorPort(nil)
  selector.recordManualFlashPort(nil)

  let polled = selector.resolve(state: cleared, devices: [first], probes: [])
  #expect(polled.monitorPort == nil)
  #expect(polled.flashPort == nil)

  let afterUnplug = selector.resolve(state: polled, devices: [], probes: [])
  let replugged = usbSerial("/dev/cu.usbserial-100", registryID: 2)
  let afterReplug = selector.resolve(state: afterUnplug, devices: [replugged], probes: [])
  #expect(afterReplug.monitorPort == replugged.id)
  #expect(afterReplug.flashPort == replugged.id)
}

@Test func respectsManualFlashMethodOverridesUntilRelevantHardwareChanges() {
  var selector = HardwareAutoSelection()
  let probe = stlink(10, serial: "SN-1")
  let usb = usbSerial("/dev/cu.usbserial-3110", registryID: 20)

  // Both connected -> defaults to SWD.
  let autoSWD = selector.resolve(
    state: HardwareAutoSelection.State(
      flashMethod: .uart, monitorPort: nil, flashPort: nil, selectedProbeID: nil),
    devices: [usb], probes: [probe])
  #expect(autoSWD.flashMethod == .swd)

  // User manually switches to UART while both remain connected.
  var manualUART = autoSWD
  manualUART.flashMethod = .uart
  selector.recordManualFlashMethod(.uart)

  let polledUART = selector.resolve(state: manualUART, devices: [usb], probes: [probe])
  #expect(polledUART.flashMethod == .uart)

  // Replugging USB within the same poll (or adding a second USB) keeps manual UART.
  let usb2 = usbSerial("/dev/cu.usbserial-3120", registryID: 21)
  let addedUSB = selector.resolve(state: polledUART, devices: [usb, usb2], probes: [probe])
  #expect(addedUSB.flashMethod == .uart)

  // Removing all UART devices while ST-LINK remains switches back to SWD.
  let onlyProbe = selector.resolve(state: addedUSB, devices: [], probes: [probe])
  #expect(onlyProbe.flashMethod == .swd)

  // User manually pre-selects SWD when only USB is connected; polling must not snap back.
  var preselectSelector = HardwareAutoSelection()
  let autoUART = preselectSelector.resolve(
    state: HardwareAutoSelection.State(
      flashMethod: .swd, monitorPort: nil, flashPort: nil, selectedProbeID: nil),
    devices: [usb], probes: [])
  #expect(autoUART.flashMethod == .uart)

  var manualSWD = autoUART
  manualSWD.flashMethod = .swd
  preselectSelector.recordManualFlashMethod(.swd)
  let waitedForProbe = preselectSelector.resolve(state: manualSWD, devices: [usb], probes: [])
  #expect(waitedForProbe.flashMethod == .swd)

  // Connecting a brand-new USB device while still having no ST-LINK switches back to UART.
  let pluggedAnotherUSB = preselectSelector.resolve(
    state: waitedForProbe, devices: [usb, usb2], probes: [])
  #expect(pluggedAnotherUSB.flashMethod == .uart)

  // Replugging ST-LINK after manually choosing UART switches back to SWD.
  var replugSelector = HardwareAutoSelection()
  let both = replugSelector.resolve(
    state: HardwareAutoSelection.State(
      flashMethod: .uart, monitorPort: nil, flashPort: nil, selectedProbeID: nil),
    devices: [usb], probes: [probe])
  var forcedUART = both
  forcedUART.flashMethod = .uart
  replugSelector.recordManualFlashMethod(.uart)
  let probeUnplugged = replugSelector.resolve(state: forcedUART, devices: [usb], probes: [])
  #expect(probeUnplugged.flashMethod == .uart)
  let probeReplugged = replugSelector.resolve(
    state: probeUnplugged, devices: [usb], probes: [stlink(11, serial: "SN-1")])
  #expect(probeReplugged.flashMethod == .swd)
}

@Test func tracksIndependentBaselinesAcrossMonitorAndFlashScopes() {
  var selector = HardwareAutoSelection()
  let first = usbSerial("/dev/cu.usbserial-100", registryID: 1)
  let second = usbSerial("/dev/cu.usbserial-200", registryID: 2)
  let third = usbSerial("/dev/cu.usbserial-300", registryID: 3)

  // Launch with 2 ambiguous USB serial ports.
  let initial = selector.resolve(
    state: HardwareAutoSelection.State(
      flashMethod: .uart, monitorPort: nil, flashPort: nil, selectedProbeID: nil),
    devices: [first, second], probes: [])
  #expect(initial.monitorPort == nil)
  #expect(initial.flashPort == nil)

  // During a build, only `.monitor` scope evaluates when `third` is plugged in.
  let duringBuild = selector.resolve(
    state: initial, devices: [first, second, third], probes: [], scope: [.monitor])
  #expect(duringBuild.monitorPort == third.id)
  #expect(duringBuild.flashPort == nil)

  // Once the build completes, `.all` runs and `.flash` still sees `third` as newly attached.
  let afterBuild = selector.resolve(
    state: duringBuild, devices: [first, second, third], probes: [], scope: .all)
  #expect(afterBuild.monitorPort == third.id)
  #expect(afterBuild.flashPort == third.id)
}

@Test func preservesActiveMonitorAndRecordsBystandersWhileConnected() {
  var selector = HardwareAutoSelection()
  let first = usbSerial("/dev/cu.usbserial-100", registryID: 1)
  let second = usbSerial("/dev/cu.usbserial-200", registryID: 2)

  let initial = selector.resolve(
    state: HardwareAutoSelection.State(
      flashMethod: .uart, monitorPort: nil, flashPort: nil, selectedProbeID: nil),
    devices: [first], probes: [])
  #expect(initial.monitorPort == first.id)

  // While listening on `first`, `second` is plugged in; `monitorPort` stays on `first`.
  let listening = selector.resolve(
    state: initial, devices: [first, second], probes: [], monitorConnected: true)
  #expect(listening.monitorPort == first.id)

  // When `first` later disconnects and listening stops, bystander `second` is not hijacked.
  let disconnected = selector.resolve(
    state: listening, devices: [second], probes: [], monitorConnected: false)
  #expect(disconnected.monitorPort == first.id)
}

@Test func preservesAndResolvesSTLinkProbeSelectionAcrossMultipleProbes() {
  var selector = HardwareAutoSelection()
  let first = stlink(1, serial: "AAA")
  let second = stlink(2, serial: "BBB")
  let third = stlink(3, serial: "CCC")
  let duplicate = stlink(4, serial: "AAA")

  #expect(first.canIdentify(among: [first]))
  #expect(first.canIdentify(among: [first, second]))
  #expect(!first.canIdentify(among: [first, duplicate]))

  // Single probe selected initially stays selected when a second probe is attached.
  let one = selector.resolve(
    state: HardwareAutoSelection.State(
      flashMethod: .uart, monitorPort: nil, flashPort: nil, selectedProbeID: nil),
    devices: [], probes: [first])
  #expect(one.selectedProbeID == first.id)

  let two = selector.resolve(state: one, devices: [], probes: [first, second])
  #expect(two.selectedProbeID == first.id)

  // Launching with two probes does not guess; attaching a third uniquely identifiable probe picks it.
  var multiSelector = HardwareAutoSelection()
  let multiLaunch = multiSelector.resolve(
    state: HardwareAutoSelection.State(
      flashMethod: .uart, monitorPort: nil, flashPort: nil, selectedProbeID: nil),
    devices: [], probes: [first, second])
  #expect(multiLaunch.flashMethod == .swd)
  #expect(multiLaunch.selectedProbeID == nil)

  let multiAdded = multiSelector.resolve(
    state: multiLaunch, devices: [], probes: [first, second, third])
  #expect(multiAdded.selectedProbeID == third.id)

  // Attaching an ambiguous probe when unselected leaves selection nil.
  var ambiguousSelector = HardwareAutoSelection()
  let ambiguousLaunch = ambiguousSelector.resolve(
    state: HardwareAutoSelection.State(
      flashMethod: .uart, monitorPort: nil, flashPort: nil, selectedProbeID: nil),
    devices: [], probes: [first, second])
  let ambiguousAdded = ambiguousSelector.resolve(
    state: ambiguousLaunch, devices: [], probes: [first, second, duplicate])
  #expect(ambiguousAdded.selectedProbeID == nil)
}

@Test func resetOverridesRestoresAutoSelectionWithoutTreatingExistingDevicesAsNew() {
  var selector = HardwareAutoSelection()
  let first = usbSerial("/dev/cu.usbserial-100", registryID: 1)
  let second = usbSerial("/dev/cu.usbserial-200", registryID: 2)
  let probe = stlink(10, serial: "SN-1")

  let connected = selector.resolve(
    state: HardwareAutoSelection.State(
      flashMethod: .uart, monitorPort: nil, flashPort: nil, selectedProbeID: nil),
    devices: [first, second], probes: [probe])
  var manual = connected
  manual.flashMethod = .uart
  selector.recordManualFlashMethod(.uart)
  #expect(
    selector.resolve(state: manual, devices: [first, second], probes: [probe]).flashMethod == .uart)

  // Switching project resets overrides: SWD is re-selected, while 2 existing USB ports are not guessed.
  selector.resetOverrides()
  let switched = selector.resolve(
    state: HardwareAutoSelection.State(
      flashMethod: .uart, monitorPort: nil, flashPort: nil, selectedProbeID: nil),
    devices: [first, second], probes: [probe])
  #expect(switched.flashMethod == .swd)
  #expect(switched.monitorPort == nil)
  #expect(switched.flashPort == nil)
}

@Test func preservesSavedFlashMethodWhenCompatibleHardwareIsConnected() {
  var selector = HardwareAutoSelection()
  let vcp = usbSerial("/dev/cu.usbmodem14203", registryID: 1)
  let probe = stlink(10, serial: "SN-1")

  // Establish baseline with both devices already connected.
  _ = selector.resolve(
    state: HardwareAutoSelection.State(
      flashMethod: .swd, monitorPort: nil, flashPort: nil, selectedProbeID: nil),
    devices: [vcp], probes: [probe])

  // Opening a project saved as UART preserves UART while serial hardware is present.
  selector.resetOverrides(preservingFlashMethod: .uart)
  let preserved = selector.resolve(
    state: HardwareAutoSelection.State(
      flashMethod: .uart, monitorPort: "/dev/cu.usbserial-old", flashPort: "/dev/cu.usbserial-old",
      selectedProbeID: nil),
    devices: [vcp], probes: [probe])
  #expect(preserved.flashMethod == .uart)
  #expect(preserved.monitorPort == vcp.id)
  #expect(preserved.flashPort == vcp.id)
  #expect(preserved.selectedProbeID == probe.id)

  // Plugging in a newly attached ST-LINK switches from saved UART to SWD.
  let newProbe = stlink(11, serial: "SN-2")
  let afterNewProbe = selector.resolve(
    state: preserved, devices: [vcp], probes: [probe, newProbe])
  #expect(afterNewProbe.flashMethod == .swd)
  #expect(afterNewProbe.selectedProbeID == probe.id)

  // Opening a project saved as UART when no USB serial is connected falls back to SWD.
  selector.resetOverrides(preservingFlashMethod: .uart)
  let noSerialFallback = selector.resolve(
    state: HardwareAutoSelection.State(
      flashMethod: .uart, monitorPort: nil, flashPort: nil, selectedProbeID: nil),
    devices: [], probes: [probe])
  #expect(noSerialFallback.flashMethod == .swd)

  // Opening a project saved as SWD when no ST-LINK is connected falls back to UART.
  selector.resetOverrides(preservingFlashMethod: .swd)
  let noProbeFallback = selector.resolve(
    state: HardwareAutoSelection.State(
      flashMethod: .swd, monitorPort: nil, flashPort: nil, selectedProbeID: nil),
    devices: [vcp], probes: [])
  #expect(noProbeFallback.flashMethod == .uart)
}

@Test func formatsSerialDeviceDisplayName() {
  let withProduct = SerialDevice(
    id: "/dev/cu.usbmodem14203", label: "cu.usbmodem14203", registryID: 1, isUSB: true,
    productName: "STM32 STLink")
  let withoutProduct = SerialDevice(
    id: "/dev/cu.usbserial-3110", label: "cu.usbserial-3110", registryID: 2, isUSB: true)

  #expect(withProduct.displayName == "STM32 STLink · cu.usbmodem14203")
  #expect(withoutProduct.displayName == "cu.usbserial-3110")
}

@Test func autoSelectionPrioritizesSWDOverDFUOverUARTAndHandlesMultiDFU() {
  var selector = HardwareAutoSelection()
  let serial = SerialDevice(
    id: "/dev/cu.usbserial-3110", label: "cu.usbserial-3110", registryID: 1, isUSB: true)
  let dfu1 = DFUDevice(id: 50, label: "STM32 BOOTLOADER", serialNumber: "DFU001")
  let dfu2 = DFUDevice(id: 51, label: "STM32 BOOTLOADER", serialNumber: "DFU002")
  let probe = STLinkProbe(id: 60, label: "STM32 STLink", serialNumber: "ST001")

  // Serial + DFU -> switches to DFU and selects sole DFU device.
  let dfuPreferred = selector.resolve(
    state: HardwareAutoSelection.State(
      flashMethod: .uart, monitorPort: nil, flashPort: nil, selectedProbeID: nil,
      selectedDFUID: nil),
    devices: [serial], probes: [], dfuDevices: [dfu1])
  #expect(dfuPreferred.flashMethod == .dfu)
  #expect(dfuPreferred.selectedDFUID == dfu1.id)
  #expect(dfuPreferred.monitorPort == serial.id)

  // Plugging in ST-LINK alongside DFU -> upgrades to SWD.
  let swdPreferred = selector.resolve(
    state: dfuPreferred, devices: [serial], probes: [probe], dfuDevices: [dfu1])
  #expect(swdPreferred.flashMethod == .swd)
  #expect(swdPreferred.selectedProbeID == probe.id)

  // Manual switch back to DFU persists across polls while ST-LINK stays connected.
  selector.recordManualFlashMethod(.dfu)
  let manualDFU = selector.resolve(
    state: HardwareAutoSelection.State(
      flashMethod: .dfu, monitorPort: serial.id, flashPort: serial.id, selectedProbeID: probe.id,
      selectedDFUID: dfu1.id),
    devices: [serial], probes: [probe], dfuDevices: [dfu1])
  #expect(manualDFU.flashMethod == .dfu)

  // Unplugging DFU while manual DFU is empty falls back to SWD.
  let fallback = selector.resolve(
    state: manualDFU, devices: [serial], probes: [probe], dfuDevices: [])
  #expect(fallback.flashMethod == .swd)
  #expect(fallback.selectedDFUID == nil)

  // Two identifiable DFU devices do not guess when none selected.
  let multiDFU = selector.resolve(
    state: HardwareAutoSelection.State(
      flashMethod: .dfu, monitorPort: nil, flashPort: nil, selectedProbeID: nil,
      selectedDFUID: nil),
    devices: [], probes: [], dfuDevices: [dfu1, dfu2])
  #expect(multiDFU.selectedDFUID == nil)
  #expect(dfu1.canIdentify(among: [dfu1, dfu2]))
  #expect(
    !DFUDevice(id: 52, label: "STM32 DFU", serialNumber: nil).canIdentify(
      among: [dfu1, DFUDevice(id: 52, label: "STM32 DFU", serialNumber: nil)]))
}

@Test func respectsProbeIdentity() throws {
  let first = STLinkProbe(id: 1, label: "ST-LINK", serialNumber: "123456")
  let other = STLinkProbe(id: 2, label: "ST-LINK", serialNumber: nil)
  let duplicate = STLinkProbe(id: 3, label: "ST-LINK", serialNumber: "123456")
  let arguments = try ChipConnection.swd(first).arguments(probes: [first, other])
  #expect(arguments.contains("sn=123456"))
  #expect(arguments.contains("mode=HOTPLUG"))
  #expect(throws: TekmorError.self) {
    try ChipConnection.swd(other).arguments(probes: [first, other])
  }
  #expect(throws: TekmorError.self) {
    try ChipConnection.swd(first).arguments(probes: [first, duplicate])
  }
}
