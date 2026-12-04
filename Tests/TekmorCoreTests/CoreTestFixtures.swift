import Foundation

func makeTemporaryTestDirectory() throws -> URL {
  let directory = FileManager.default.temporaryDirectory
    .appendingPathComponent("TekmorTests-\(UUID())", isDirectory: true)
  try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: false)
  return directory
}

func withTemporaryTestDirectory(_ action: (URL) throws -> Void) throws {
  let directory = try makeTemporaryTestDirectory()
  defer { try? FileManager.default.removeItem(at: directory) }
  try action(directory)
}

func makeTestELF() -> Data {
  var data = Data(repeating: 0, count: 0x110)
  data.replaceSubrange(0..<7, with: [0x7f, 69, 76, 70, 1, 1, 1])
  setTestELFWord(&data, at: 16, value: 2 | (40 << 16))  // ET_EXEC and ARM
  setTestELFWord(&data, at: 20, value: 1)
  setTestELFWord(&data, at: 28, value: 52)
  setTestELFWord(&data, at: 40, value: 52 | (32 << 16))
  setTestELFWord(&data, at: 44, value: 1)
  setTestELFWord(&data, at: 52, value: 1)
  setTestELFWord(&data, at: 56, value: 0x100)
  setTestELFWord(&data, at: 60, value: 0x0800_0000)
  setTestELFWord(&data, at: 64, value: 0x0800_0000)
  setTestELFWord(&data, at: 68, value: 16)
  setTestELFWord(&data, at: 72, value: 16)
  setTestELFWord(&data, at: 76, value: 5)
  setTestELFWord(&data, at: 0x100, value: 0x2000_c000)
  setTestELFWord(&data, at: 0x104, value: 0x0800_000d)
  return data
}

func setTestELFWord(_ data: inout Data, at offset: Int, value: Int) {
  for index in 0..<4 {
    data[offset + index] = UInt8(truncatingIfNeeded: value >> (index * 8))
  }
}

func writeExecutable(_ file: URL, body: String) throws {
  try ("#!/bin/sh\n" + body + "\n").write(to: file, atomically: true, encoding: .utf8)
  try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: file.path)
}
