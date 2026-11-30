import Foundation
import Testing
@testable import Katydid

@Suite struct LegacySettingsTests {
    @Test func copiesOnlyIntoAnEmptyDomain() {
        let old: [String: Any] = ["onboarded": true, "targetLanguage": "en"]
        #expect(LegacySettings.carried(current: nil, legacy: old)?.count == 2)
        #expect(LegacySettings.carried(current: [:], legacy: old)?["targetLanguage"] as? String == "en")
        #expect(LegacySettings.carried(current: ["onboarded": false], legacy: old) == nil)
        #expect(LegacySettings.carried(current: nil, legacy: nil) == nil)
        #expect(LegacySettings.carried(current: nil, legacy: [:]) == nil)
    }

    @Test func mapsBothBuildsToTheirOldDomains() {
        #expect(LegacySettings.domains["com.rrimoe.katydid"] == "com.wquguru.cicada")
        #expect(LegacySettings.domains["com.rrimoe.katydid.dev"] == "com.wquguru.cicada.dev")
        #expect(LegacySettings.domains["com.wquguru.cicada"] == nil)
    }
}
