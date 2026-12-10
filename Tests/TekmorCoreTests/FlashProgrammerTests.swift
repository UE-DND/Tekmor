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

@Test func parsesOptionBytesAndDecodesRDPLevels() {
  let rdp0Output = """
    \u{001B}[32mST-LINK SN  : 00112233\u{001B}[0m
    Voltage     : 3.29V
    OPTION BYTES BANK: 0
       Read Out Protection:
         RDP          : 0xAA (Level 0, no protection)
       BOR Level:
         BOR_LEV      : 0x0 (BOR Level 0)
       User Configuration:
         nSWBOOT0     : 0x1 (BOOT0 taken from PH3/BOOT0 pin)
    """
  let parsed0 = OptionBytesInfo.parse(rdp0Output)
  #expect(parsed0.rdpLevel == .level0)
  #expect(parsed0.rdpValue == "0xAA")
  #expect(!parsed0.isReadProtected)
  #expect(parsed0.entries.count == 3)
  #expect(
    parsed0.entries[0]
      == OptionByteEntry(name: "RDP", value: "0xAA", description: "Level 0, no protection"))
  #expect(parsed0.entries[1].name == "BOR_LEV")
  #expect(parsed0.entries[2].name == "nSWBOOT0")

  let parsedHalf = OptionBytesInfo.parse(
    "OPTION BYTES\nRDP : 0x55 (Level 0.5, only non-secure debug access is possible)\n")
  #expect(parsedHalf.rdpLevel == .levelHalf)
  #expect(parsedHalf.rdpValue == "0x55")
  #expect(!parsedHalf.isReadProtected)
  #expect(OptionBytesInfo.parse("OPTION BYTES\nRDP : 0x55\n").rdpLevel == .unknown)
  #expect(
    OptionBytesInfo.parse("OPTION BYTES\nRDP : 0x55 (Level 1, read protection)\n").rdpLevel
      == .level1)

  let parsed1 = OptionBytesInfo.parse("OPTION BYTES\nRDP : 0xBB (Level 1, read protection)\n")
  #expect(parsed1.rdpLevel == .level1)
  #expect(parsed1.rdpValue == "0xBB")
  #expect(parsed1.isReadProtected)

  let parsed2 = OptionBytesInfo.parse("OPTION BYTES\nRDP : 0xCC (Level 2, chip locked)\n")
  #expect(parsed2.rdpLevel == .level2)
  #expect(parsed2.isReadProtected)

  let parsedUnknown = OptionBytesInfo.parse("OPTION BYTES\nBOR_LEV : 0x0\n")
  #expect(parsedUnknown.rdpLevel == .unknown)
  #expect(!parsedUnknown.isReadProtected)
}

@Test func parsesCubeTargetInformation() throws {
  let info = try ChipInformation.parseProgrammer(
    """
    \u{001B}[39;49m\u{001B}[0mDevice ID : 0x414
    Device name : STM32F101/F103 High-density
    NVM size : 256 KBytes
    Device type : MCU
    Revision ID : Rev X
    Voltage : 3.27V
    BL Version : --
    """)
  #expect(info.id == 0x414)
  #expect(info.flashBytes == 256 * 1024)
  #expect(info.bootloader == nil)
  #expect(throws: TekmorError.self) {
    try ChipInformation.parseProgrammer("Error: No STM32 target found!")
  }
}

@Test func cubeWriteRejectsChangedTargetsAndRequiresPositiveVerification() async throws {
  let directory = try makeTemporaryTestDirectory()
  defer { try? FileManager.default.removeItem(at: directory) }
  let tool = directory.appendingPathComponent("cube")
  try #"""
  #!/bin/sh
  root=$(/usr/bin/dirname "$0")
  printf '%s\n' "$*" >> "$root/commands"
  case "$*" in
      *' -w '*)
          shift 6
          /bin/cp "$1" "$root/written.hex" || exit 1
          if [ -f "$root/fail-verify" ]; then
              printf 'Error: verification failed\n'
          else
              printf 'Download verified successfully\n'
          fi
          ;;
      *' -rst'*) printf 'Reset is performed\n' ;;
      *) /bin/cat "$root/target" ;;
  esac
  """#.write(to: tool, atomically: true, encoding: .utf8)
  try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: tool.path)
  let target = directory.appendingPathComponent("target")
  let first = "Device ID: 0x413\nDevice name: STM32F407xx\nFlash size: 1 MBytes\nVoltage: 3.28V\n"
  try first.write(to: target, atomically: true, encoding: .utf8)
  let probe = STLinkProbe(id: 1, label: "ST-LINK", serialNumber: "1234")
  let connection = ChipConnection.swd(probe)
  let programmer = CubeProgrammer(
    cli: CubeCLI(executable: tool),
    isPresent: { _ in true }, probes: { [probe] })
  let info = try await programmer.read(connection)
  let image = try FirmwareImage(data: makeTestELF(), format: "elf")
  try first.replacingOccurrences(of: "0x413", with: "0x415").write(
    to: target, atomically: true, encoding: .utf8)
  await #expect(throws: TekmorError.self) {
    try await programmer.write(image, to: connection, confirmed: info)
  }
  let commands = directory.appendingPathComponent("commands")
  #expect(!(try String(contentsOf: commands, encoding: .utf8)).contains(" -w "))
  try first.replacingOccurrences(of: "3.28V", with: "3.27V").write(
    to: target, atomically: true, encoding: .utf8)
  try await programmer.write(image, to: connection, confirmed: info)
  #expect(try Data(contentsOf: directory.appendingPathComponent("written.hex")) == image.intelHEX())

  let binary = try FirmwareImage(
    data: Data([1, 2, 3, 4]), format: "bin", binaryAddress: 0x0802_0000)
  try await programmer.write(binary, to: connection, confirmed: info)
  #expect(
    (try String(contentsOf: commands, encoding: .utf8)).contains("firmware.bin 0x08020000 -v"))

  try Data().write(to: directory.appendingPathComponent("fail-verify"))
  await #expect(throws: FlashFailure.self) {
    try await programmer.write(image, to: connection, confirmed: info)
  }
  #expect(!(try String(contentsOf: commands, encoding: .utf8)).contains(" -rst"))
  try await programmer.reset(connection)

  let absent = CubeProgrammer(
    cli: CubeCLI(executable: tool),
    isPresent: { _ in false }, probes: { [] })
  await #expect(throws: TekmorError.self) { try await absent.read(connection) }
}

@Test func cubeTimeoutRetainsVerificationAndIndependentResetEvidence() async throws {
  let directory = try makeTemporaryTestDirectory()
  defer { try? FileManager.default.removeItem(at: directory) }
  let tool = directory.appendingPathComponent("cube")
  try writeExecutable(
    tool,
    body: #"""
      root=$(/usr/bin/dirname "$0")
      case "$*" in
          *' -w '*) [ ! -f "$root/verified" ] || printf 'Download verified successfully\n'; exec /bin/sleep 30 ;;
          *' -rst') [ ! -f "$root/reset" ] || printf 'Reset is performed\n'; exec /bin/sleep 30 ;;
          *) printf 'Device ID: 0x413\nDevice name: STM32F407xx\nFlash size: 1 MBytes\n' ;;
      esac
      """#)
  let probe = STLinkProbe(id: 1, label: "ST-LINK", serialNumber: "1234")
  let connection = ChipConnection.swd(probe)
  let programmer = CubeProgrammer(
    cli: CubeCLI(executable: tool),
    isPresent: { _ in true }, probes: { [probe] },
    deadline: { _, _ in .milliseconds(150) }, resetDeadline: .milliseconds(150))
  let info = try await programmer.read(connection)
  let image = try FirmwareImage(data: makeTestELF(), format: "elf")
  await expectFlashFailure(.init(write: .unknown)) {
    try await programmer.write(image, to: connection, confirmed: info)
  }
  try Data().write(to: directory.appendingPathComponent("verified"))
  await expectFlashFailure(.init(write: .verified)) {
    try await programmer.write(image, to: connection, confirmed: info)
  }
  await expectFlashFailure(.init(write: .verified, reset: .unconfirmed)) {
    try await programmer.reset(connection, confirmed: info)
  }
  try Data().write(to: directory.appendingPathComponent("reset"))
  await expectFlashFailure(.init(write: .verified, reset: .confirmed)) {
    try await programmer.reset(connection, confirmed: info)
  }
}

private func expectFlashFailure(_ expected: FlashProgress, action: () async throws -> Void) async {
  do {
    try await action()
    Issue.record("Expected flashing to fail")
  } catch let error as FlashFailure {
    #expect(error.progress == expected)
  } catch {
    Issue.record("Unexpected flash error \(error)")
  }
}

@Test func programmerReadsOptionBytesDumpsFlashAndStartsDFUApplication() async throws {
  let directory = URL.temporaryDirectory.appendingPathComponent("TekmorCubeEnh-\(UUID())")
  try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
  defer { try? FileManager.default.removeItem(at: directory) }

  let executable = directory.appendingPathComponent("cube")
  let script = #"""
    #!/bin/sh
    root=$(/usr/bin/dirname "$0")
    printf '%s\n' "$*" >> "$root/commands"
    case "$*" in
      'programmer '*'-ob displ')
        printf 'OPTION BYTES BANK: 0\nRDP : 0xAA (Level 0, no protection)\nBOR_LEV : 0x0 (BOR 0)\n' ;;
      'programmer '*'--upload '*)
        for output do :; done
        /bin/cp "$root/upload.${output##*.}" "$output" ;;
      'programmer '*'-w '*)
        printf 'Download verified successfully\n' ;;
      'programmer '*'--start'*)
        printf 'Start operation achieved successfully\n' ;;
      'programmer '*)
        printf 'Device ID: 0x413\nDevice name: STM32F407xx\nFlash size: 16 bytes\n' ;;
      *) exit 5 ;;
    esac
    """#
  try Data(script.utf8).write(to: executable)
  try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: executable.path)

  let dfu = DFUDevice(id: 77, label: "STM32 BOOTLOADER", serialNumber: "DFU77")
  let connection = ChipConnection.dfu(dfu)
  let programmer = CubeProgrammer(
    cli: CubeCLI(executable: executable),
    isPresent: { _ in true },
    probes: { [] },
    dfuDevices: { [dfu] })

  let ob = try await programmer.readOptionBytes(connection)
  #expect(ob.rdpLevel == .level0)
  #expect(ob.entries.count == 2)

  let chip = try await programmer.read(connection)
  let fullData = Data(0..<16)
  let uploadBIN = directory.appendingPathComponent("upload.bin")
  try fullData.write(to: uploadBIN)
  let dumpDestination = directory.appendingPathComponent("backup.bin")
  let dumpedBytes = try await programmer.dumpFlash(
    from: connection, confirmed: chip, to: dumpDestination)
  #expect(dumpedBytes == fullData.count)
  #expect(try Data(contentsOf: dumpDestination) == fullData)

  try fullData.dropLast().write(to: uploadBIN)
  await #expect(throws: TekmorError.self) {
    _ = try await programmer.dumpFlash(from: connection, confirmed: chip, to: dumpDestination)
  }
  #expect(try Data(contentsOf: dumpDestination) == fullData)

  let start = FirmwareImage.standardFlashStart
  let fullHEX = try FirmwareImage(data: fullData, format: "bin", binaryAddress: start).intelHEX()
  let uploadHEX = directory.appendingPathComponent("upload.hex")
  let hexDestination = directory.appendingPathComponent("backup.hex")
  try fullHEX.write(to: uploadHEX)
  _ = try await programmer.dumpFlash(from: connection, confirmed: chip, to: hexDestination)
  #expect(try Data(contentsOf: hexDestination) == fullHEX)

  let shiftedHEX = try FirmwareImage(
    data: fullData, format: "bin", binaryAddress: start + 1
  ).intelHEX()
  try shiftedHEX.write(to: uploadHEX)
  await #expect(throws: TekmorError.self) {
    _ = try await programmer.dumpFlash(from: connection, confirmed: chip, to: hexDestination)
  }
  #expect(try Data(contentsOf: hexDestination) == fullHEX)

  let image = try FirmwareImage(
    data: Data([1, 2, 3, 4]), format: "bin", binaryAddress: 0x0800_0000)
  try await programmer.write(image, to: connection, confirmed: chip)
  try await programmer.startDFUApplication(connection, address: 0x0800_0000, log: { _ in })

  let commands = try String(
    contentsOf: directory.appendingPathComponent("commands"), encoding: .utf8)
  #expect(commands.contains("port=USB1 sn=DFU77 -ob displ"))
  #expect(commands.contains("--upload 0x08000000 0x10"))
  #expect(commands.contains("--start 0x08000000"))
}

@Test func resolvesCapacityFromAnUnambiguousSTRegister() throws {
  try withTemporaryTestDirectory { directory in
    let file = directory.appendingPathComponent("STM32_Prog_DB_0x413.xml")
    try """
    <Device><Variant>
    <FlashSize><ReadRegister address="0x1FFF7A22" mask="0xFFF" value="0x400"/></FlashSize>
    <FLASHSIZE><ReadRegister address="0x1FFF7A22" mask="0xFFF" value="0x200"/></FLASHSIZE>
    </Variant></Device>
    """.write(to: file, atomically: true, encoding: .utf8)
    let parsed = try CubeProgrammer.FlashCapacityRegister.definition(at: file)
    let definition = try #require(parsed)
    #expect(definition.address == 0x1FFF_7A22)
    #expect(definition.bytes(from: 0xFFFF_0400) == 1024 * 1024)
    #expect(definition.bytes(from: 0xFFFF_FFFF) == nil)
  }
}

@Test func capacityDatabaseSupportsDirectAddressesAndRejectsAmbiguity() throws {
  try withTemporaryTestDirectory { directory in
    let file = directory.appendingPathComponent("target.xml")
    try "<Device><FlashSize address=\"0x1FFFF7E0\" default=\"0x80000\"/></Device>".write(
      to: file, atomically: true, encoding: .utf8)
    let parsed = try CubeProgrammer.FlashCapacityRegister.definition(at: file)
    let register = try #require(parsed)
    #expect(register.address == 0x1FFF_F7E0)
    #expect(register.bytes(from: 0xFFFF_0040) == 64 * 1024)
    #expect(register.bytes(from: 0xFFFF_FFFF) == nil)
    try "<Device><FlashSize address=\"0x1FFFF7E0\"/><FlashSize address=\"0x1FFF7A22\"/></Device>"
      .write(to: file, atomically: true, encoding: .utf8)
    #expect(try CubeProgrammer.FlashCapacityRegister.definition(at: file) == nil)
    try
      "<Device><FlashSize><ReadRegister address=\"0x1FFF7A22\" mask=\"0xFFF\"/><ReadRegister address=\"0x1FFFF7E0\" mask=\"0xFFFF\"/></FlashSize></Device>"
      .write(to: file, atomically: true, encoding: .utf8)
    #expect(try CubeProgrammer.FlashCapacityRegister.definition(at: file) == nil)
  }
}

@Test func cubeUARTReadsRealCapacityAndReusesBootloaderSession() async throws {
  let directory = try makeTemporaryTestDirectory()
  defer { try? FileManager.default.removeItem(at: directory) }
  let tool = directory.appendingPathComponent("cube")
  try #"""
  #!/bin/sh
  root=$(/usr/bin/dirname "$0")
  printf '%s\n' "$*" >> "$root/commands"
  case "$*" in
      *' --upload '*)
          shift 5
          test "$1" = "--upload" && test "$2" = "0x1FFFF7E0" && test "$3" = "4" || exit 1
          printf '\100\000\377\377' > "$4"
          ;;
      *' -w '*)
          if [ "$5" != "noinit=1" ]; then exit 1; fi
          printf 'Download verified successfully\n'
          ;;
      '--json --resolve programmer')
          printf '{"command":["%s/bin/programmer"]}\n' "$root"
          ;;
      *)
          printf 'Chip ID: 0x410\nDevice name: STM32F101/F102/F103 Medium-density\n'
          printf 'NVM size: 128 KBytes (default)\nBootLoader protocol version: 2.2\n'
          ;;
  esac
  """#.write(to: tool, atomically: true, encoding: .utf8)
  try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: tool.path)
  let database = directory.appendingPathComponent("Data_Base")
  try FileManager.default.createDirectory(at: database, withIntermediateDirectories: false)
  try "<Device><FlashSize address=\"0x1FFFF7E0\" default=\"0x20000\"/></Device>".write(
    to: database.appendingPathComponent("STM32_Prog_DB_0x410.xml"), atomically: true,
    encoding: .utf8
  )
  let device = SerialDevice(id: "/dev/cu.example", label: "example", registryID: 5)
  let connection = ChipConnection.uart(device)
  let programmer = CubeProgrammer(
    cli: CubeCLI(executable: tool),
    isPresent: { _ in true }, probes: { [] })
  let info = try await programmer.read(connection)
  #expect(info.id == 0x410)
  #expect(info.flashBytes == 64 * 1024)
  #expect(info.bootloader == "2.2")
  let fits = try FirmwareImage(data: Data([1, 2, 3, 4]), format: "bin", binaryAddress: 0x0800_FFFC)
  try await programmer.write(fits, to: connection, confirmed: info)
  let tooLarge = try FirmwareImage(
    data: Data([1, 2, 3, 4]), format: "bin", binaryAddress: 0x0801_0000)
  await #expect(throws: TekmorError.self) {
    try await programmer.write(tooLarge, to: connection, confirmed: info)
  }
  let logged = try String(contentsOf: directory.appendingPathComponent("commands"), encoding: .utf8)
  #expect(logged.contains("noinit=1 --upload 0x1FFFF7E0 4"))
  #expect(logged.split(whereSeparator: \.isNewline).filter { $0.contains(" -w ") }.count == 1)
  let capacityDefinition = database.appendingPathComponent("STM32_Prog_DB_0x410.xml")
  try FileManager.default.removeItem(at: capacityDefinition)
  let unknown = try await programmer.read(connection)
  #expect(unknown.flashBytes == nil)
  await #expect(throws: TekmorError.self) {
    try await programmer.write(fits, to: connection, confirmed: unknown)
  }

  try FileManager.default.createDirectory(
    at: capacityDefinition, withIntermediateDirectories: false)
  do {
    _ = try await programmer.read(connection)
    Issue.record("Expected STM32 database read failure")
  } catch let error as NSError {
    #expect(error.domain == NSCocoaErrorDomain)
    #expect(error.userInfo[NSFilePathErrorKey] as? String == capacityDefinition.path)
  }
}
