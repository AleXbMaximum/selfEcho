#if os(macOS)
import AppKit
import Carbon.HIToolbox
import Foundation

/// What a global shortcut on this Mac does.
public enum ShortcutAction: String, CaseIterable, Sendable {
    case toggleWindow
    case captureScreenshot

    public var title: String {
        switch self {
        case .toggleWindow: "Open or hide selfEcho"
        case .captureScreenshot: "Capture screenshot"
        }
    }
}

/// A global keyboard shortcut stored with Carbon virtual key code and Carbon modifier bits so
/// `GlobalHotKeys` can register it without Accessibility permission.
public struct ShortcutKey: Codable, Equatable, Hashable, Sendable {
    public static let cmdMask = UInt32(cmdKey)
    public static let shiftMask = UInt32(shiftKey)
    public static let optionMask = UInt32(optionKey)
    public static let controlMask = UInt32(controlKey)

    public var keyCode: UInt32
    public var modifiers: UInt32

    public init(keyCode: UInt32, modifiers: UInt32) {
        self.keyCode = keyCode
        self.modifiers = modifiers
    }

    public init(event: NSEvent) {
        self.init(keyCode: UInt32(event.keyCode), modifiers: Self.carbonModifiers(from: event.modifierFlags))
    }

    public var isValid: Bool {
        problem == nil
    }

    /// Why this combination cannot be a global shortcut, in words for the user; `nil` when it can.
    ///
    /// A global shortcut takes its keys from every app. Command with a letter, digit, space or
    /// punctuation alone is a shortcut in nearly all of them (⌘C, ⌘S, ⌘Q, ⌘Space), so those keys
    /// need Option or Control, or Command with Shift. Command alone goes with a function key.
    public var problem: String? {
        guard let key = Self.keys[keyCode] else { return "selfEcho cannot use this key in a shortcut." }
        let primary = modifiers & (Self.cmdMask | Self.optionMask | Self.controlMask)
        if key.isFunctionKey {
            return primary == 0 ? "Hold Command, Option or Control with the key." : nil
        }
        if modifiers & (Self.optionMask | Self.controlMask) != 0 { return nil }
        if modifiers & Self.cmdMask != 0 {
            return modifiers & Self.shiftMask != 0
                ? nil
                : "Other apps use Command with this key. Add Option or Control."
        }
        return "Hold Option or Control with the key."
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

    /// The `NSMenuItem` key equivalent, which AppKit reads in the current keyboard layout.
    @MainActor
    public var menuKeyEquivalent: String {
        guard let key = Self.keys[keyCode] else { return "" }
        if let function = key.functionCharacter { return function }
        if keyCode == UInt32(kVK_Space) { return " " }
        return label.lowercased()
    }

    /// Compact macOS display form, such as `⌥⌘A`.
    @MainActor
    public var displayString: String {
        var parts = ""
        if (modifiers & Self.controlMask) != 0 { parts += "⌃" }
        if (modifiers & Self.optionMask) != 0 { parts += "⌥" }
        if (modifiers & Self.shiftMask) != 0 { parts += "⇧" }
        if (modifiers & Self.cmdMask) != 0 { parts += "⌘" }
        return parts + label
    }

    /// Spoken words for error messages, such as `Option+Command+A`.
    @MainActor
    public var spokenName: String {
        var parts: [String] = []
        if (modifiers & Self.controlMask) != 0 { parts.append("Control") }
        if (modifiers & Self.optionMask) != 0 { parts.append("Option") }
        if (modifiers & Self.shiftMask) != 0 { parts.append("Shift") }
        if (modifiers & Self.cmdMask) != 0 { parts.append("Command") }
        parts.append(label)
        return parts.joined(separator: "+")
    }

    /// What the key types in the current keyboard layout, so a French layout shows the key US
    /// keyboards label A as Q. Function keys and Space have names instead.
    @MainActor
    private var label: String {
        guard let key = Self.keys[keyCode] else { return "Key \(keyCode)" }
        if key.isFunctionKey || keyCode == UInt32(kVK_Space) { return key.name }
        return KeyboardLayout.character(for: keyCode)?.uppercased() ?? key.name
    }

    private struct Key {
        /// The name on a US keyboard.
        let name: String
        /// `NSF1FunctionKey` and its kin, for a function key.
        var functionCharacter: String?

        var isFunctionKey: Bool { functionCharacter != nil }
    }

    private static let keys: [UInt32: Key] = {
        let typing: [Int: String] = [
            kVK_ANSI_A: "A", kVK_ANSI_S: "S", kVK_ANSI_D: "D", kVK_ANSI_F: "F", kVK_ANSI_H: "H", kVK_ANSI_G: "G",
            kVK_ANSI_Z: "Z", kVK_ANSI_X: "X", kVK_ANSI_C: "C", kVK_ANSI_V: "V", kVK_ANSI_B: "B", kVK_ANSI_Q: "Q",
            kVK_ANSI_W: "W", kVK_ANSI_E: "E", kVK_ANSI_R: "R", kVK_ANSI_Y: "Y", kVK_ANSI_T: "T", kVK_ANSI_1: "1",
            kVK_ANSI_2: "2", kVK_ANSI_3: "3", kVK_ANSI_4: "4", kVK_ANSI_6: "6", kVK_ANSI_5: "5",
            kVK_ANSI_Equal: "=", kVK_ANSI_9: "9", kVK_ANSI_7: "7", kVK_ANSI_Minus: "-", kVK_ANSI_8: "8",
            kVK_ANSI_0: "0", kVK_ANSI_RightBracket: "]", kVK_ANSI_O: "O", kVK_ANSI_U: "U",
            kVK_ANSI_LeftBracket: "[", kVK_ANSI_I: "I", kVK_ANSI_P: "P", kVK_ANSI_L: "L", kVK_ANSI_J: "J",
            kVK_ANSI_Quote: "'", kVK_ANSI_K: "K", kVK_ANSI_Semicolon: ";", kVK_ANSI_Backslash: "\\",
            kVK_ANSI_Comma: ",", kVK_ANSI_Slash: "/", kVK_ANSI_N: "N", kVK_ANSI_M: "M", kVK_ANSI_Period: ".",
            kVK_Space: "Space", kVK_ANSI_Grave: "`",
        ]
        let function: [Int: (String, Int)] = [
            kVK_F1: ("F1", NSF1FunctionKey), kVK_F2: ("F2", NSF2FunctionKey), kVK_F3: ("F3", NSF3FunctionKey),
            kVK_F4: ("F4", NSF4FunctionKey), kVK_F5: ("F5", NSF5FunctionKey), kVK_F6: ("F6", NSF6FunctionKey),
            kVK_F7: ("F7", NSF7FunctionKey), kVK_F8: ("F8", NSF8FunctionKey), kVK_F9: ("F9", NSF9FunctionKey),
            kVK_F10: ("F10", NSF10FunctionKey), kVK_F11: ("F11", NSF11FunctionKey), kVK_F12: ("F12", NSF12FunctionKey),
        ]
        var keys: [UInt32: Key] = [:]
        for (code, name) in typing { keys[UInt32(code)] = Key(name: name) }
        for (code, (name, character)) in function {
            keys[UInt32(code)] = Key(name: name, functionCharacter: String(utf16CodeUnits: [UniChar(character)], count: 1))
        }
        return keys
    }()
}

/// Reads the current keyboard layout. Text Input Sources must be read on the main thread.
@MainActor
private enum KeyboardLayout {
    static func character(for keyCode: UInt32) -> String? {
        // An input method such as Pinyin has no layout of its own; the system then types
        // shortcuts in the ASCII-capable layout under it.
        for copy in [TISCopyCurrentKeyboardLayoutInputSource, TISCopyCurrentASCIICapableKeyboardLayoutInputSource] {
            guard let source = copy()?.takeRetainedValue(),
                  let pointer = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData) else { continue }
            let data = Unmanaged<CFData>.fromOpaque(pointer).takeUnretainedValue()
            guard let bytes = CFDataGetBytePtr(data) else { continue }
            return bytes.withMemoryRebound(to: UCKeyboardLayout.self, capacity: 1) { layout in
                var deadKeys: UInt32 = 0
                var length = 0
                var characters = [UniChar](repeating: 0, count: 4)
                let status = UCKeyTranslate(
                    layout, UInt16(keyCode), UInt16(kUCKeyActionDisplay), 0, UInt32(LMGetKbdType()),
                    OptionBits(kUCKeyTranslateNoDeadKeysMask), &deadKeys, characters.count, &length, &characters
                )
                guard status == noErr, length > 0 else { return nil }
                let character = String(utf16CodeUnits: characters, count: length)
                return character.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : character
            }
        }
        return nil
    }
}

/// Why a shortcut cannot be set, for the row it belongs to.
public struct ShortcutError: LocalizedError, Equatable, Sendable {
    public let action: ShortcutAction
    public let reason: String

    public var errorDescription: String? { reason }
}

/// Device-local global shortcuts on this Mac. `nil` turns a shortcut off.
public struct ShortcutPreferences: Codable, Equatable, Sendable {
    public private(set) var toggleWindow: ShortcutKey?
    public private(set) var captureScreenshot: ShortcutKey?

    public init(toggleWindow: ShortcutKey?, captureScreenshot: ShortcutKey?) {
        self.toggleWindow = toggleWindow
        self.captureScreenshot = captureScreenshot
    }

    public static let defaults = ShortcutPreferences(
        toggleWindow: ShortcutKey(keyCode: UInt32(kVK_ANSI_L), modifiers: ShortcutKey.optionMask | ShortcutKey.cmdMask),
        captureScreenshot: ShortcutKey(keyCode: UInt32(kVK_ANSI_A), modifiers: ShortcutKey.optionMask | ShortcutKey.cmdMask)
    )

    public subscript(action: ShortcutAction) -> ShortcutKey? {
        switch action {
        case .toggleWindow: toggleWindow
        case .captureScreenshot: captureScreenshot
        }
    }

    /// These preferences with `action` on `key`, refused when the key is not allowed or another
    /// action already has it.
    public func setting(_ action: ShortcutAction, to key: ShortcutKey?) throws(ShortcutError) -> ShortcutPreferences {
        var next = self
        switch action {
        case .toggleWindow: next.toggleWindow = key
        case .captureScreenshot: next.captureScreenshot = key
        }
        guard let key else { return next }
        if let problem = key.problem { throw ShortcutError(action: action, reason: problem) }
        if let other = ShortcutAction.allCases.first(where: { $0 != action && self[$0] == key }) {
            throw ShortcutError(action: action, reason: "Already used for \(other.title).")
        }
        return next
    }

    /// Checks preferences read back from storage, which an older version may have saved under
    /// other rules.
    public func validated() throws(ShortcutError) -> ShortcutPreferences {
        var checked = ShortcutPreferences(toggleWindow: nil, captureScreenshot: nil)
        for action in ShortcutAction.allCases {
            checked = try checked.setting(action, to: self[action])
        }
        return checked
    }
}
#endif
