import Foundation
import Testing

@testable import TekmorCore

@MainActor
struct WorkflowFixture {
  let project: URL
  let image: URL
  let cube: CubeCLI
  let probe = STLinkProbe(id: 17, label: "ST-LINK", serialNumber: "SERIAL")

  init() throws {
    project = try makeTemporaryTestDirectory()
    image = project.appendingPathComponent("input.elf")
    try makeTestELF().write(to: image)
    try Data("{}".utf8).write(to: project.appendingPathComponent("CMakePresets.json"))
    try writeMockBundles(in: project)
    let database = project.appendingPathComponent("cmake/Data_Base")
    try FileManager.default.createDirectory(at: database, withIntermediateDirectories: true)
    try Data("# Main configure input\n".utf8).write(
      to: project.appendingPathComponent("CMakeLists.txt"))
    try Data("# Included configure input\n".utf8).write(
      to: project.appendingPathComponent("cmake/targets.cmake"))
    try
      "<Device><FlashSize><ReadRegister address=\"0x1FFF7A22\" mask=\"0xFFF\"/></FlashSize></Device>"
      .write(
        to: database.appendingPathComponent("STM32_Prog_DB_0x413.xml"), atomically: true,
        encoding: .utf8
      )
    let executable = project.appendingPathComponent("cube")
    cube = CubeCLI(executable: executable)
    try writeExecutable(
      executable,
      body: #"""
        root=$(/usr/bin/dirname "$0")
        printf '%s\n' "$*" >> "$root/commands"
        case "$*" in
            '--version') printf 'Mock CubeCLI\n' ;;
            '--json bundle list') /bin/cat "$root/bundles.json" ;;
            '--json --resolve '*) printf '{"command":["%s/cmake/bin/cmake"],"bundle":{"name":"cmake","version":"1.0"}}\n' "$root" ;;
            'bundle install '*)
                [ ! -f "$root/fail-install" ] || exit 2
                /bin/cp "$root/prepared-bundles.json" "$root/bundles.json" ;;
            'cmake --list-presets=configure') printf '  "Debug"\n' ;;
            'cmake --build '*)
                [ ! -f "$root/fail-build" ] || exit 2
                /bin/cp "$root/input.elf" "$3/Blink.elf" ;;
            'cmake '*)
                while [ "$1" != -B ]; do [ "$#" -gt 0 ] || exit 3; shift; done
                reply="$2/.cmake/api/v1/reply"
                /bin/mkdir -p "$reply"
                printf '%s' '{"cmake":{"generator":{"name":"Ninja"}},"reply":{"codemodel-v2":{"jsonFile":"model.json"},"toolchains-v1":{"jsonFile":"toolchains.json"},"cmakeFiles-v1":{"jsonFile":"inputs.json"}}}' > "$reply/index-test.json"
                globs='[]'
                if [ -f "$root/configure-dependent-glob" ]; then
                    globs='[{"expression":"src/*.c"}]'
                fi
                printf '{"version":{"minor":1},"inputs":[{"path":"CMakeLists.txt"},{"path":"cmake/targets.cmake"}],"globsDependent":%s}' "$globs" > "$reply/inputs.json"
                printf '{"toolchains":[{"language":"C","compiler":{"path":"%s"}}]}\n' "$ARM_GNU_GCC" > "$reply/toolchains.json"
                if [ -f "$root/multiple-targets" ]; then
                    printf '%s' '{"configurations":[{"targets":[{"name":"Blink","jsonFile":"target.json"},{"name":"Other","jsonFile":"target.json"}]}]}' > "$reply/model.json"
                else
                    printf '%s' '{"configurations":[{"targets":[{"name":"Blink","jsonFile":"target.json"}]}]}' > "$reply/model.json"
                fi
                printf '%s' '{"type":"EXECUTABLE","artifacts":[{"path":"Blink.elf"}]}' > "$reply/target.json" ;;
            'programmer '*--upload*)
                for output do :; done
                printf '\000\004\000\000' > "$output" ;;
            'programmer '*'-w '*)
                printf 'Download verified successfully\n'
                [ ! -f "$root/hang-write" ] || exec /bin/sleep 30 ;;
            'programmer '*'-rst') printf 'Reset is performed\n' ;;
            'programmer '*'-e all') printf 'Mass erase successfully achieved\n' ;;
            'programmer '*--start*)
                [ ! -f "$root/fail-start" ] || exit 8
                printf 'Start operation achieved successfully\n' ;;
            'programmer '*)
                if [ -f "$root/uart-already-synced" ]; then
                    case "$*" in *'noinit=1'*) ;; *) exit 9 ;; esac
                fi
                if [ -f "$root/changed-target" ]; then id=0x415; else id=0x413; fi
                printf 'Device ID: %s\nDevice name: STM32F407xx\nFlash size: 1 MBytes\n' "$id" ;;
            *) exit 4 ;;
        esac
        """#)
  }

  var workflow: STM32Workflow {
    STM32Workflow(builder: CMakeBuild(cache: project.appendingPathComponent("cache"))) {
      [programmer] _ in programmer
    }
  }

  var programmer: CubeProgrammer {
    let probe = probe
    return CubeProgrammer(
      cli: cube, isPresent: { _ in true }, probes: { [probe] },
      deadline: { _, _ in .milliseconds(500) })
  }

  func context(
    method: FlashMethod = .swd, confirmedTarget: STM32Workflow.ConfirmedTarget? = nil
  ) -> STM32Workflow.Context {
    var configuration = ProjectConfiguration()
    configuration.flash = method
    return .init(
      project: project, configuration: configuration, cube: cube, confirmedTarget: confirmedTarget)
  }

  func commands() throws -> String {
    try String(contentsOf: project.appendingPathComponent("commands"), encoding: .utf8)
  }

  func remove() { try? FileManager.default.removeItem(at: project) }
}

private func writeMockBundles(in directory: URL) throws {
  let tools = [
    ("cmake", "cmake", "cmake"),
    ("gnu-tools-for-stm32", "gcc", "arm-none-eabi-gcc"),
    ("ninja", "ninja", "ninja"),
  ]
  var entries: [[String: Any]] = []
  for (name, folder, executable) in tools {
    let root = directory.appendingPathComponent(folder)
    let bin = root.appendingPathComponent("bin")
    try FileManager.default.createDirectory(at: bin, withIntermediateDirectories: true)
    try writeExecutable(
      bin.appendingPathComponent(executable), body: "printf 'Mock version 1.0\\n'")
    if folder == "gcc" {
      try writeExecutable(
        bin.appendingPathComponent("arm-none-eabi-g++"), body: "printf 'Mock version 1.0\\n'")
    }
    entries.append([
      "path": root.path, "details": ["name": name, "version": "1.0", "platform": "aarch64-darwin"],
    ])
  }
  let data = try JSONSerialization.data(withJSONObject: entries, options: [.sortedKeys])
  try data.write(to: directory.appendingPathComponent("bundles.json"))
}

func addMockCompilerVersion(in directory: URL, version: String) throws {
  let root = directory.appendingPathComponent("gcc-" + version)
  let bin = root.appendingPathComponent("bin")
  try FileManager.default.createDirectory(at: bin, withIntermediateDirectories: true)
  for name in ["arm-none-eabi-gcc", "arm-none-eabi-g++"] {
    try writeExecutable(
      bin.appendingPathComponent(name), body: "printf 'Mock version \(version)\\n'")
  }
  let file = directory.appendingPathComponent("bundles.json")
  var bundles = try #require(
    JSONSerialization.jsonObject(with: Data(contentsOf: file)) as? [[String: Any]])
  bundles.append([
    "path": root.path,
    "details": ["name": "gnu-tools-for-stm32", "version": version, "platform": "aarch64-darwin"],
  ])
  try JSONSerialization.data(withJSONObject: bundles).write(to: file)
}
