import Foundation

enum LegacySettings {
    static let domains = ["com.rrimoe.katydid": "com.wquguru.cicada",
                          "com.rrimoe.katydid.dev": "com.wquguru.cicada.dev"]

    static func carried(current: [String: Any]?, legacy: [String: Any]?) -> [String: Any]? {
        guard current?.isEmpty ?? true, let legacy, !legacy.isEmpty else { return nil }
        return legacy
    }

    static func migrate(_ defaults: UserDefaults = .standard, bundleID: String? = Bundle.main.bundleIdentifier) {
        guard let bundleID, let old = domains[bundleID],
              let values = carried(current: defaults.persistentDomain(forName: bundleID),
                                   legacy: defaults.persistentDomain(forName: old)) else { return }
        defaults.setPersistentDomain(values, forName: bundleID)
        debugLog("settings: copied \(values.count) keys from \(old)")
    }
}
