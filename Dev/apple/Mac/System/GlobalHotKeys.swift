import AppKit
import Carbon.HIToolbox
import SelfEchoKit

/// Registers system-wide macOS hotkeys via Carbon `RegisterEventHotKey`.
///
/// Carbon hotkeys require no Accessibility or Input Monitoring permission, work under Hardened
/// Runtime and cost nothing while idle. Registration succeeds even when another app registered
/// the same combination, and then both are told of the press; `kEventHotKeyExclusive` reports
/// only another exclusive registration, and silences every later non-exclusive one, so it is not
/// used. Which combinations may be used at all is `ShortcutKey.problem`'s rule.
@MainActor
final class GlobalHotKeys {
    struct InstallError: LocalizedError {
        let status: OSStatus

        var errorDescription: String? {
            "macOS did not let selfEcho listen for its shortcuts (error \(status)), so they do not work."
        }
    }

    private let signature: OSType = 0x5345_484B // 'SEHK'
    private var handlerRef: EventHandlerRef?
    private var registered: [ShortcutAction: EventHotKeyRef] = [:]
    private var preferences: ShortcutPreferences?
    private var suspended = false
    private let onTrigger: @MainActor (ShortcutAction) -> Void

    init(onTrigger: @escaping @MainActor (ShortcutAction) -> Void) throws {
        self.onTrigger = onTrigger
        let status = installHandler()
        guard status == noErr else { throw InstallError(status: status) }
    }

    isolated deinit {
        unregisterAll()
        if let handlerRef {
            RemoveEventHandler(handlerRef)
        }
    }

    /// Registers `preferences` in place of the shortcuts before, and says why any failed, by
    /// action. While suspended they are kept for `resume()`.
    func apply(_ preferences: ShortcutPreferences) -> [ShortcutAction: String] {
        self.preferences = preferences
        unregisterAll()
        guard !suspended else { return [:] }
        var errors: [ShortcutAction: String] = [:]
        for action in ShortcutAction.allCases {
            guard let key = preferences[action] else { continue }
            if let error = register(key, as: action) { errors[action] = error }
        }
        return errors
    }

    /// Lets the Settings window record a combination that is in use here.
    func suspend() {
        suspended = true
        unregisterAll()
    }

    func resume() -> [ShortcutAction: String] {
        suspended = false
        guard let preferences else { return [:] }
        return apply(preferences)
    }

    private func register(_ key: ShortcutKey, as action: ShortcutAction) -> String? {
        if let problem = key.problem { return problem }
        var ref: EventHotKeyRef?
        let status = RegisterEventHotKey(
            key.keyCode, key.modifiers, EventHotKeyID(signature: signature, id: Self.id(of: action)),
            GetApplicationEventTarget(), 0, &ref
        )
        if status == OSStatus(eventHotKeyExistsErr) {
            return "\(key.spokenName) is already in use."
        }
        guard status == noErr, let ref else {
            return "macOS could not set up \(key.spokenName) (error \(status))."
        }
        registered[action] = ref
        return nil
    }

    private static func id(of action: ShortcutAction) -> UInt32 {
        switch action {
        case .toggleWindow: 1
        case .captureScreenshot: 2
        }
    }

    private func unregisterAll() {
        for ref in registered.values {
            UnregisterEventHotKey(ref)
        }
        registered.removeAll()
    }

    private func installHandler() -> OSStatus {
        var eventType = EventTypeSpec(
            eventClass: OSType(kEventClassKeyboard),
            eventKind: UInt32(kEventHotKeyPressed)
        )
        let userData = Unmanaged.passUnretained(self).toOpaque()
        return InstallEventHandler(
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
                    guard let action = ShortcutAction.allCases.first(where: { GlobalHotKeys.id(of: $0) == rawID }) else {
                        return
                    }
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
