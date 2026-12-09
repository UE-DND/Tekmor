import Foundation
import Testing

@testable import TekmorCore

@Test func coreLocalizationSwitchesBetweenChineseAndEnglish() throws {
  let previous = TekmorLocalization.language
  defer { TekmorLocalization.language = previous }

  let failure = CommandResult(status: 2, output: "", errorOutput: "boom")

  TekmorLocalization.language = .zhHans
  do {
    try failure.requireSuccess("配置 CMake")
    Issue.record("Expected requireSuccess to throw")
  } catch let error as TekmorError {
    let description = try #require(error.errorDescription)
    #expect(description.contains("配置 CMake 失败（退出码 2）"))
    #expect(description.contains("boom"))
  }

  TekmorLocalization.language = .english
  do {
    try failure.requireSuccess("Configuring CMake")
    Issue.record("Expected requireSuccess to throw")
  } catch let error as TekmorError {
    let description = try #require(error.errorDescription)
    #expect(description.contains("Configuring CMake failed (exit code 2)"))
    #expect(description.contains("boom"))
  }
  var invalid = ProjectConfiguration()
  invalid.cmake.configurePreset = ""
  do {
    try invalid.validate()
    Issue.record("Expected invalid preset validation to throw")
  } catch let error as TekmorError {
    #expect(error.errorDescription == "Invalid CMake preset name.")
  }
}

@Test func languageSelectionPreservesRegionalPreferences() {
  var components = Locale.Components(identifier: "en_GB")
  components.hourCycle = .zeroToTwentyThree
  components.firstDayOfWeek = .monday
  components.calendar = .gregorian
  components.numberingSystem = .init("latn")
  let regionalLocale = Locale(components: components)

  for language in [AppLanguage.zhHans, .english] {
    let locale = language.locale(overriding: regionalLocale)
    #expect(locale.region == regionalLocale.region)
    #expect(locale.hourCycle == regionalLocale.hourCycle)
    #expect(locale.firstDayOfWeek == regionalLocale.firstDayOfWeek)
    #expect(locale.calendar.identifier == regionalLocale.calendar.identifier)
    #expect(locale.numberingSystem == regionalLocale.numberingSystem)
    #expect(locale.currency == regionalLocale.currency)
    #expect(locale.measurementSystem == regionalLocale.measurementSystem)
  }
  #expect(AppLanguage.zhHans.locale(overriding: regionalLocale).language.languageCode == .chinese)
  #expect(AppLanguage.english.locale(overriding: regionalLocale).language.languageCode == .english)
}

@Test func localizedResourcesUseSelectedLanguageAndPreserveIntegerArguments() throws {
  try withTemporaryTestDirectory { directory in
    let translations = [
      "en": ["ordered": "%2$@ has %1$lld items"],
      "zh-Hans": ["ordered": "%2$@有 %1$lld 项"],
    ]
    for (code, values) in translations {
      let folder = directory.appendingPathComponent("\(code).lproj")
      try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
      let data = try PropertyListSerialization.data(
        fromPropertyList: values, format: .xml, options: 0)
      try data.write(to: folder.appendingPathComponent("Localizable.strings"))
    }

    let count = Int(Int32.max) + 1
    let name = "Firmware %08X"
    let resource = LocalizedStringResource(
      "ordered", defaultValue: "\(count) items for \(name)", bundle: .atURL(directory)
    )
    let englishCount = count.formatted(.number.locale(AppLanguage.english.locale))
    let chineseCount = count.formatted(.number.locale(AppLanguage.zhHans.locale))
    #expect(
      TekmorLocalization.string(resource, language: .english)
        == "Firmware %08X has \(englishCount) items")
    #expect(
      TekmorLocalization.string(resource, language: .zhHans) == "Firmware %08X有 \(chineseCount) 项")

    let missing = LocalizedStringResource(
      "missing", defaultValue: "Fallback \(count)", bundle: .atURL(directory)
    )
    #expect(TekmorLocalization.string(missing, language: .english) == "Fallback \(englishCount)")
    #expect(TekmorLocalization.string(missing, language: .zhHans) == "Fallback \(chineseCount)")
  }
}
