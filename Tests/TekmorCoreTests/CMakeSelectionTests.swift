import TekmorCore
import Testing

struct CMakeSelectionTests {
  @Test func preservesExplicitPresetAndOnlyDefaultsWhenAllowed() {
    let names = ["Release", "Debug", "Debug"]
    let explicit = CMakeBuild.selectPreset(
      from: names, options: CMakeSettings(configurePreset: "Missing"), chooseDefault: true)
    #expect(explicit.names == ["Debug", "Release"])
    #expect(explicit.selected == "Missing")
    #expect(
      CMakeBuild.selectPreset(from: names, options: CMakeSettings(), chooseDefault: true)
        .selected == "Debug")
    #expect(
      CMakeBuild.selectPreset(from: names, options: CMakeSettings(), chooseDefault: false)
        .selected == nil)
    #expect(
      CMakeBuild.selectPreset(
        from: names, options: CMakeSettings(toolchainFile: "arm.cmake"), chooseDefault: true
      )
      .selected == nil)
  }

  @Test func distinguishesReplacingAMissingTargetFromDefaultingToASoleTarget() {
    #expect(
      CMakeBuild.selectTarget("Blink", from: ["Blink", "Other"], replaceMissing: true) == "Blink")
    #expect(
      CMakeBuild.selectTarget("Missing", from: ["Blink", "Other"], replaceMissing: true) == nil)
    #expect(CMakeBuild.selectTarget("Missing", from: ["Blink"], replaceMissing: true) == "Blink")
    #expect(CMakeBuild.selectTarget("Missing", from: ["Blink"], replaceMissing: false) == nil)
    #expect(CMakeBuild.selectTarget(nil, from: ["Blink"], replaceMissing: false) == "Blink")
  }
}
