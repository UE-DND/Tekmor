import Foundation
import Testing

@testable import TekmorCore

@Test func processGroupsCancelDescendantsHoldingLogPipes() async {
  let (messages, log) = AsyncStream<String>.makeStream()
  let task = Task {
    defer { log.finish() }
    return try await CommandRunner().run(
      URL(filePath: "/bin/sh"),
      [
        "-c", "trap '' TERM; /bin/sleep 30 & printf 'ready\\n'; wait",
      ]
    ) { message in
      log.yield(message)
    }
  }
  for await message in messages where message.contains("ready") {
    task.cancel()
    break
  }

  await #expect(throws: CancellationError.self) { try await task.value }
}

@Test func boundedHardwareCommandsTimeOut() async throws {
  let started = ContinuousClock.now
  await #expect(throws: CommandTimeout.self) {
    try await CommandRunner().run(URL(filePath: "/bin/sleep"), ["30"], timeout: .milliseconds(100))
  }
  #expect(started.duration(to: .now) < .seconds(5))
}

@Test func timeoutRetainsOutputFromProcessGroupHoldingPipes() async throws {
  do {
    _ = try await CommandRunner().run(
      URL(filePath: "/bin/sh"),
      [
        "-c", "trap '' TERM; /bin/sleep 30 & printf 'before deadline\\n' >&2; wait",
      ], timeout: .milliseconds(150))
    Issue.record("Expected the process group to time out")
  } catch let error as CommandTimeout {
    #expect(error.result?.errorOutput == "before deadline\n")
    #expect(error.result?.status == 137)
  }
}
