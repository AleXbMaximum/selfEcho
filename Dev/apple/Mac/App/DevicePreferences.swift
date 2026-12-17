import Foundation
import SelfEchoKit

/// What this Mac keeps for itself in its user defaults, apart from the settings the core keeps.
/// A demo and each `--data-dir` keep their own, so two copies on one Mac do not share them.
struct DevicePreferences {
    struct Key<Value: Codable> {
        fileprivate let base: String
    }

    private let options: LaunchOptions

    init(options: LaunchOptions) {
        self.options = options
    }

    /// `nil` when nothing was saved; throws when what was saved cannot be read.
    func load<Value>(_ key: Key<Value>) throws -> Value? {
        guard let data = UserDefaults.standard.data(forKey: name(key)) else { return nil }
        return try PropertyListDecoder().decode(Value.self, from: data)
    }

    func save<Value>(_ value: Value, as key: Key<Value>) throws {
        UserDefaults.standard.set(try PropertyListEncoder().encode(value), forKey: name(key))
    }

    private func name<Value>(_ key: Key<Value>) -> String {
        if options.demo { return "Demo\(key.base)" }
        if let dir = options.dataDir { return "\(key.base).\(dir)" }
        return key.base
    }
}

extension DevicePreferences.Key where Value == MacLaunchers {
    static var launchers: Self { Self(base: "MacLaunchers") }
}

extension DevicePreferences.Key where Value == ShortcutPreferences {
    static var shortcuts: Self { Self(base: "MacShortcuts") }
}

extension DevicePreferences.Key where Value == ScreenshotSettings {
    static var screenshots: Self { Self(base: "MacScreenshotSettings") }
}
