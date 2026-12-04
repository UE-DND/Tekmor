import Foundation
import Testing

@testable import TekmorCore

@Test func elfCountsAllocatedSectionsAndValidatesUARTVector() throws {
  var data = makeTestELF()
  let strings = Data([0] + Array(".isr_vector\0.text\0.data\0.bss\0.debug_info\0".utf8))
  data.append(strings)
  let table = data.count
  data.append(Data(repeating: 0, count: 7 * 40))
  setTestELFWord(&data, at: 32, value: table)
  setTestELFWord(&data, at: 46, value: 40 | (7 << 16))
  data[50] = 1
  setTestELFWord(&data, at: table + 40 + 4, value: 3)
  setTestELFWord(&data, at: table + 40 + 16, value: 0x110)
  setTestELFWord(&data, at: table + 40 + 20, value: strings.count)
  let sections = [
    (1, 1, 2, 0x0800_0000, 0x100, 8),
    (13, 1, 6, 0x0800_0008, 0x108, 8),
    (19, 1, 3, 0x2000_0000, 0x10c, 4),
    (25, 8, 3, 0x2000_0004, 0, 36),
    (30, 1, 0, 0, 0x110, 3),
  ]
  for (index, section) in sections.enumerated() {
    let header = table + (index + 2) * 40
    for (field, value) in [section.0, section.1, section.2, section.3, section.4, section.5]
      .enumerated()
    {
      setTestELFWord(&data, at: header + field * 4, value: value)
    }
  }
  let image = try FirmwareImage(data: data, format: "elf")
  #expect(image.internalFlashBytes == 16)
  #expect(image.staticRAMBytes == 40)
  #expect(image.sections?.map(\.name) == [".isr_vector", ".text", ".data", ".bss"])
  #expect(image.applicationStartAddress == 0x0800_0000)

  setTestELFWord(&data, at: 0x104, value: 0x0801_000d)
  #expect(try FirmwareImage(data: data, format: "elf").applicationStartAddress == nil)
  setTestELFWord(&data, at: table + 3 * 40, value: strings.count)
  let corruptSections = try FirmwareImage(data: data, format: "elf")
  #expect(corruptSections.staticRAMBytes == nil)
  #expect(corruptSections.internalFlashBytes == 16)
}

@Test func genericFirmwareUsesPhysicalAddressesAndKeepsGaps() throws {
  var data = makeTestELF()
  setTestELFWord(&data, at: 44, value: 2)
  setTestELFWord(&data, at: 64, value: 0x0802_0000)
  setTestELFWord(&data, at: 84, value: 1)
  setTestELFWord(&data, at: 88, value: 0x108)
  setTestELFWord(&data, at: 92, value: 0x2400_0000)
  setTestELFWord(&data, at: 96, value: 0x0804_0010)
  setTestELFWord(&data, at: 100, value: 8)
  setTestELFWord(&data, at: 104, value: 12)  // .data initializer only, excluding zero-filled bytes
  let image = try FirmwareImage(data: data, format: "elf")
  #expect(image.ranges == [0x0802_0000..<0x0802_0010, 0x0804_0010..<0x0804_0018])
  #expect(image.byteCount == 24)
  try image.validateInternalFlash(capacity: 1024 * 1024)
  #expect(throws: TekmorError.self) { try image.validateInternalFlash(capacity: 256 * 1024) }
  #expect(throws: TekmorError.self) { try image.validateInternalFlash(capacity: nil) }
  #expect(try FirmwareImage(data: image.intelHEX(), format: "hex").segments == image.segments)

  setTestELFWord(&data, at: 96, value: 0x0802_0004)
  #expect(throws: TekmorError.self) { try FirmwareImage(data: data, format: "elf") }
  #expect(throws: TekmorError.self) { try FirmwareImage(data: data.dropLast(), format: "elf") }
}

@Test func armELFStructuralChecksAcceptReadOnlySegmentsAndSlicedData() throws {
  let original = makeTestELF()
  let slice = (Data([0]) + original).dropFirst()
  #expect(slice.startIndex == 1)
  #expect(
    try FirmwareImage(data: slice, format: "elf").segments.first?.bytes
      == original.subdata(in: 0x100..<0x110))

  var invalid = original
  setTestELFWord(&invalid, at: 72, value: 15)  // p_memsz smaller than p_filesz
  #expect(throws: TekmorError.self) { try FirmwareImage(data: invalid, format: "elf") }

  var noExecutableSegment = original
  setTestELFWord(&noExecutableSegment, at: 76, value: 4)  // read-only, no execute bit
  let cubeImage = try FirmwareImage(data: noExecutableSegment, format: "elf")
  try cubeImage.validateInternalFlash(capacity: 256 * 1024)

  var lastBytes = original
  setTestELFWord(&lastBytes, at: 64, value: 0xffff_fff0)
  #expect(try FirmwareImage(data: lastBytes, format: "elf").ranges == [0xffff_fff0..<0x1_0000_0000])
  setTestELFWord(&lastBytes, at: 64, value: 0xffff_fff1)
  #expect(throws: TekmorError.self) { try FirmwareImage(data: lastBytes, format: "elf") }
}

@Test func hexChecksumAndBinaryAddressAreValidated() throws {
  let bytes = Data([0x00, 0x12, 0x34, 0x56])
  let image = try FirmwareImage(data: bytes, format: "bin", binaryAddress: 0x0800_FFFE)
  #expect(image.binaryAddress == 0x0800_FFFE)
  #expect(image.ranges == [0x0800_FFFE..<0x0801_0002])
  let decoded = try FirmwareImage(data: image.intelHEX(), format: "hex")
  #expect(decoded.ranges == image.ranges)
  #expect(decoded.segments.flatMap(\.bytes) == Array(bytes))
  #expect(throws: TekmorError.self) { try FirmwareImage(data: bytes, format: "bin") }
  #expect(throws: TekmorError.self) {
    try FirmwareImage(data: bytes, format: "bin", binaryAddress: 0xFFFF_FFFF)
  }
  #expect(throws: TekmorError.self) {
    try FirmwareImage(data: Data(":00000001FE\n".utf8), format: "hex")
  }
  #expect(throws: TekmorError.self) {
    try FirmwareImage(data: Data(":020000040800F2\n".utf8), format: "hex")
  }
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

  let oversizedHex = """
    :020000040800F2
    :02000000AABB99
    :020000040D00ED
    :02000000CCDD55
    :00000001FF
    """
  let oversizedImage = try FirmwareImage(data: Data(oversizedHex.utf8), format: "hex")
  let spanError = #expect(throws: TekmorError.self) {
    try oversizedImage.flatBinary(fillByte: 0xFF)
  }
  #expect(spanError?.localizedDescription.contains("64 MiB") == true)
}
