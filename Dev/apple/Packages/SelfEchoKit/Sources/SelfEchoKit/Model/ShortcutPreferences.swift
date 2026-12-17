#if os(macOS)
import AppKit
import Foundation

/// A global keyboard shortcut stored with Carbon virtual key code and Carbon modifier bits so
/// `GlobalHotKeys` can register it without Accessibility permission.
public struct ShortcutKey: Codable, Equatable, Hashable, Sendable {
    public static let cmdMask: UInt32 = 0x0100
    public static let shiftMask: UInt32 = 0x0200
    public static let optionMask: UInt32 = 0x0800
    public static let controlMask: UInt32 = 0x1000

    public var keyCode: UInt32
    public var modifiers: UInt32

    public init(keyCode: UInt32, modifiers: UInt32) {
        self.keyCode = keyCode
        self.modifiers = modifiers
    }

    public init?(event: NSEvent) {
        let code = UInt32(event.keyCode)
        guard !Self.modifierOnlyKeyCodes.contains(code), Self.keyLabel(for: code) != nil else { return nil }
        let mods = Self.carbonModifiers(from: event.modifierFlags)
        guard Self.hasPrimaryModifier(mods) else { return nil }
        self.keyCode = code
        self.modifiers = mods
    }

    public var isValid: Bool {
        !Self.modifierOnlyKeyCodes.contains(keyCode)
            && Self.keyLabel(for: keyCode) != nil
            && Self.hasPrimaryModifier(modifiers)
    }

    public static func hasPrimaryModifier(_ modifiers: UInt32) -> Bool {
        (modifiers & (cmdMask | optionMask | controlMask)) != 0
    }

    public static func carbonModifiers(from flags: NSEvent.ModifierFlags) -> UInt32 {
        var mask: UInt32 = 0
        if flags.contains(.command) { mask |= cmdMask }
        if flags.contains(.shift) { mask |= shiftMask }
        if flags.contains(.option) { mask |= optionMask }
        if flags.contains(.control) { mask |= controlMask }
        return mask
    }

    public var cocoaModifiers: NSEvent.ModifierFlags {
        var flags: NSEvent.ModifierFlags = []
        if (modifiers & Self.controlMask) != 0 { flags.insert(.control) }
        if (modifiers & Self.optionMask) != 0 { flags.insert(.option) }
        if (modifiers & Self.shiftMask) != 0 { flags.insert(.shift) }
        if (modifiers & Self.cmdMask) != 0 { flags.insert(.command) }
        return flags
    }

    /// Lowercase key equivalent for `NSMenuItem` when the key is a single character.
    public var menuKeyEquivalent: String {
        guard let label = Self.keyLabel(for: keyCode), label.count == 1 else { return "" }
        return label.lowercased()
    }

    /// Compact macOS display form, such as `⌥⌘A`.
    public var displayString: String {
        var parts = ""
        if (modifiers & Self.controlMask) != 0 { parts += "⌃" }
        if (modifiers & Self.optionMask) != 0 { parts += "⌥" }
        if (modifiers & Self.shiftMask) != 0 { parts += "⇧" }
        if (modifiers & Self.cmdMask) != 0 { parts += "⌘" }
        parts += Self.keyLabel(for: keyCode) ?? "Key(\(keyCode))"
        return parts
    }

    /// Spoken words for error messages, such as `Option+Command+A`.
    public var spokenName: String {
        var parts: [String] = []
        if (modifiers & Self.controlMask) != 0 { parts.append("Control") }
        if (modifiers & Self.optionMask) != 0 { parts.append("Option") }
        if (modifiers & Self.shiftMask) != 0 { parts.append("Shift") }
        if (modifiers & Self.cmdMask) != 0 { parts.append("Command") }
        parts.append(Self.keyLabel(for: keyCode) ?? "Key(\(keyCode))")
        return parts.joined(separator: "+")
    }

    private static let modifierOnlyKeyCodes: Set<UInt32> = [54, 55, 56, 57, 58, 59, 60, 61, 62, 63]

    public static func keyLabel(for keyCode: UInt32) -> String? {
        keyLabels[keyCode]
    }

    private static let keyLabels: [UInt32: String] = [
        0: "A", 1: "S", 2: "D", 3: "F", 4: "H", 5: "G", 6: "Z", 7: "X", 8: "C", 9: "V",
        11: "B", 12: "Q", 13: "W", 14: "E", 15: "R", 16: "Y", 17: "T",
        18: "1", 19: "2", 20: "3", 21: "4", 22: "6", 23: "5", 24: "=", 25: "9", 26: "7",
        27: "-", 28: "8", 29: "0", 30: "]", 31: "O", 32: "U", 33: "[", 34: "I", 35: "P",
        37: "L", 38: "J", 39: "'", 40: "K", 41: ";", 42: "\\", 43: ",", 44: "/", 45: "N",
        46: "M", 47: ".", 49: "Space", 50: "`",
        96: "F5", 97: "F6", 98: "F7", 99: "F3", 100: "F8", 101: "F9", 103: "F11",
        109: "F10", 111: "F12", 118: "F4", 120: "F2", 122: "F1",
    ]
}

/// Device-local global shortcuts on this Mac.
public struct ShortcutPreferences: Codable, Equatable, Sendable {
    public static let defaultToggle = ShortcutKey(keyCode: 37, modifiers: ShortcutKey.optionMask | ShortcutKey.cmdMask)
    public static let defaultCapture = ShortcutKey(keyCode: 0, modifiers: ShortcutKey.optionMask | ShortcutKey.cmdMask)

    public var toggleWindow: ShortcutKey?
    public var captureScreenshot: ShortcutKey?

    public init(
        toggleWindow: ShortcutKey? = ShortcutPreferences.defaultToggle,
        captureScreenshot: ShortcutKey? = ShortcutPreferences.defaultCapture
    ) {
        self.toggleWindow = toggleWindow
        self.captureScreenshot = captureScreenshot
    }

    public static let defaults = ShortcutPreferences()

    public func validated() throws -> ShortcutPreferences {
        if let toggle = toggleWindow, !toggle.isValid {
            throw CocoaError(.coderValueNotFound)
        }
        if let capture = captureScreenshot, !capture.isValid {
            throw CocoaError(.coderValueNotFound)
        }
        return self
    }
}
#endif
