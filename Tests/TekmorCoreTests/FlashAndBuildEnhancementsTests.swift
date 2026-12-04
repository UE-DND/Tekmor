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

@Test func exportsFlatBinaryWithGapFilling() throws {
  let hex = """
    :020000040800F2
    :02000000AABB99
    :02000600CCDD4F
    :00000001FF
    """
  let image = try FirmwareImage(data: Data(hex.utf8), format: "hex")
  let exported = try image.flatBinary(fillByte: 0xFF)
  #expect(exported.baseAddress == 0x0800_0000)
  #expect(exported.data == Data([0xAA, 0xBB, 0xFF, 0xFF, 0xFF, 0xFF, 0xCC, 0xDD]))
}

@Test func nonPresetCMakeBuildUsesSelectedBuildTypeAndDistinctCacheDirectories() async throws {
  let root = URL.temporaryDirectory.appendingPathComponent("TekmorBuildType-\(UUID())")
  let project = root.appendingPathComponent("project")
  let cache = root.appendingPathComponent("cache")
  let gccDir = root.appendingPathComponent("gcc/bin")
  let cmakeDir = root.appendingPathComponent("cmake/bin")
  let ninjaDir = root.appendingPathComponent("ninja/bin")
  try FileManager.default.createDirectory(at: project, withIntermediateDirectories: true)
  try FileManager.default.createDirectory(at: gccDir, withIntermediateDirectories: true)
  try FileManager.default.createDirectory(at: cmakeDir, withIntermediateDirectories: true)
  try FileManager.default.createDirectory(at: ninjaDir, withIntermediateDirectories: true)
  defer { try? FileManager.default.removeItem(at: root) }

  try Data("# toolchain\n".utf8).write(to: project.appendingPathComponent("arm-gcc.cmake"))
  try Data("# project\n".utf8).write(to: project.appendingPathComponent("CMakeLists.txt"))
  let gcc = gccDir.appendingPathComponent("arm-none-eabi-gcc")
  let gxx = gccDir.appendingPathComponent("arm-none-eabi-g++")
  let cmake = cmakeDir.appendingPathComponent("cmake")
  let ninja = ninjaDir.appendingPathComponent("ninja")
  for tool in [gcc, gxx, cmake, ninja] {
    try Data("#!/bin/sh\nprintf '1.0\\n'\n".utf8).write(to: tool)
    try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: tool.path)
  }

  let bundlesJSON = """
    [
      {"path":"\(root.appendingPathComponent("cmake").path)","details":{"name":"cmake","version":"1.0","platform":"all"}},
      {"path":"\(root.appendingPathComponent("ninja").path)","details":{"name":"ninja","version":"1.0","platform":"all"}},
      {"path":"\(root.appendingPathComponent("gcc").path)","details":{"name":"gnu-tools-for-stm32","version":"1.0","platform":"all"}}
    ]
    """
  try Data(bundlesJSON.utf8).write(to: root.appendingPathComponent("bundles.json"))

  let cube = root.appendingPathComponent("cube")
  let script = #"""
    #!/bin/sh
    root=$(/usr/bin/dirname "$0")
    printf '%s\n' "$*" >> "$root/commands"
    case "$*" in
      '--version') printf 'Mock CubeCLI\n' ;;
      '--json bundle list') /bin/cat "$root/bundles.json" ;;
      '--json --resolve '*) printf '{"command":["%s/cmake/bin/cmake"],"bundle":{"name":"cmake","version":"1.0"}}\n' "$root" ;;
      'cmake '*)
        while [ "$1" != -B ]; do [ "$#" -gt 0 ] || exit 3; shift; done
        reply="$2/.cmake/api/v1/reply"
        /bin/mkdir -p "$reply"
        printf '%s' '{"cmake":{"generator":{"name":"Ninja"}},"reply":{"codemodel-v2":{"jsonFile":"model.json"},"toolchains-v1":{"jsonFile":"toolchains.json"},"cmakeFiles-v1":{"jsonFile":"inputs.json"}}}' > "$reply/index-test.json"
        printf '{"version":{"minor":1},"inputs":[{"path":"CMakeLists.txt"}],"globsDependent":[]}' > "$reply/inputs.json"
        printf '{"toolchains":[{"language":"C","compiler":{"path":"%s/gcc/bin/arm-none-eabi-gcc"}}]}\n' "$root" > "$reply/toolchains.json"
        printf '%s' '{"configurations":[{"targets":[{"name":"App","jsonFile":"target.json"}]}]}' > "$reply/model.json"
        printf '%s' '{"type":"EXECUTABLE","artifacts":[{"path":"App.elf"}]}' > "$reply/target.json" ;;
      *) exit 4 ;;
    esac
    """#
  try Data(script.utf8).write(to: cube)
  try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: cube.path)

  let builder = CMakeBuild(cache: cache)
  let cli = CubeCLI(executable: cube)
  let debugSelection = try await builder.configure(
    project: project,
    options: CMakeSettings(toolchainFile: "arm-gcc.cmake", buildType: .debug),
    cli: cli)
  let releaseSelection = try await builder.configure(
    project: project,
    options: CMakeSettings(toolchainFile: "arm-gcc.cmake", buildType: .release),
    cli: cli)
  #expect(debugSelection.directory != releaseSelection.directory)

  let logged = try String(contentsOf: root.appendingPathComponent("commands"), encoding: .utf8)
  #expect(logged.contains("-DCMAKE_BUILD_TYPE=Debug"))
  #expect(logged.contains("-DCMAKE_BUILD_TYPE=Release"))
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

@Test func deviceMonitorStartsAndStopsCleanly() {
  let monitor = DeviceMonitor {}
  monitor.stop()
  monitor.stop()
}
