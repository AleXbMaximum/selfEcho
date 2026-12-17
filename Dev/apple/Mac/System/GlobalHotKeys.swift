import AppKit
import Carbon.HIToolbox
import SelfEchoKit

/// Registers system-wide macOS hotkeys via Carbon `RegisterEventHotKey`.
///
/// Carbon hotkeys require no Accessibility or Input Monitoring permission, work under Hardened
/// Runtime, consume zero CPU while idle, and fail loudly when another app owns the key combo.
@MainActor
final class GlobalHotKeys {
    enum Action: UInt32, CaseIterable {
        case toggleWindow = 1
        case captureScreenshot = 2
    }

    private let signature: OSType = 0x5345_484B // 'SEHK'
    private var handlerRef: EventHandlerRef?
    private var hotKeyRefs: [Action: EventHotKeyRef] = [:]
    private var activePreferences = ShortcutPreferences.defaults
    private var suspended = false
    private let onTrigger: @MainActor (Action) -> Void

    init(onTrigger: @escaping @MainActor (Action) -> Void) {
        self.onTrigger = onTrigger
        installHandler()
    }

    isolated deinit {
        for ref in hotKeyRefs.values {
            UnregisterEventHotKey(ref)
        }
        if let handlerRef {
            RemoveEventHandler(handlerRef)
        }
    }

    /// Applies the given preferences and returns any per-action registration errors.
    @discardableResult
    func apply(_ preferences: ShortcutPreferences) -> [Action: String] {
        activePreferences = preferences
        unregisterAll()
        guard !suspended else { return [:] }
        var errors: [Action: String] = [:]
        if let toggle = preferences.toggleWindow {
            if let error = register(toggle, as: .toggleWindow) {
                errors[.toggleWindow] = error
            }
        }
        if let capture = preferences.captureScreenshot {
            if let error = register(capture, as: .captureScreenshot) {
                errors[.captureScreenshot] = error
            }
        }
        return errors
    }

    /// Suspends global hotkeys while the user records a new shortcut in Settings.
    func setSuspended(_ isSuspended: Bool) {
        guard suspended != isSuspended else { return }
        suspended = isSuspended
        if suspended {
            unregisterAll()
        } else {
            _ = apply(activePreferences)
        }
    }

    private func register(_ shortcut: ShortcutKey, as action: Action) -> String? {
        guard shortcut.isValid else {
            return "\(shortcut.spokenName) is not a valid shortcut."
        }
        var ref: EventHotKeyRef?
        let hotKeyID = EventHotKeyID(signature: signature, id: action.rawValue)
        let status = RegisterEventHotKey(
            shortcut.keyCode,
            shortcut.modifiers,
            hotKeyID,
            GetApplicationEventTarget(),
            0,
            &ref
        )
        guard status == noErr, let ref else {
            return "Could not register \(shortcut.spokenName) because another app is using it."
        }
        hotKeyRefs[action] = ref
        return nil
    }

    private func unregisterAll() {
        for ref in hotKeyRefs.values {
            UnregisterEventHotKey(ref)
        }
        hotKeyRefs.removeAll()
    }

    private func installHandler() {
        var eventType = EventTypeSpec(
            eventClass: OSType(kEventClassKeyboard),
            eventKind: UInt32(kEventHotKeyPressed)
        )
        let userData = Unmanaged.passUnretained(self).toOpaque()
        InstallEventHandler(
            GetApplicationEventTarget(),
            { _, event, userData -> OSStatus in
                guard let event, let userData else { return OSStatus(eventNotHandledErr) }
                var hotKeyID = EventHotKeyID()
                let status = GetEventParameter(
                    event,
                    EventParamName(kEventParamDirectObject),
                    EventParamType(typeEventHotKeyID),
                    nil,
                    MemoryLayout<EventHotKeyID>.size,
                    nil,
                    &hotKeyID
                )
                guard status == noErr else { return status }
                let manager = Unmanaged<GlobalHotKeys>.fromOpaque(userData).takeUnretainedValue()
                let rawID = hotKeyID.id
                Task { @MainActor in
                    guard let action = Action(rawValue: rawID) else { return }
                    manager.onTrigger(action)
                }
                return noErr
            },
            1,
            &eventType,
            userData,
            &handlerRef
        )
    }
}
