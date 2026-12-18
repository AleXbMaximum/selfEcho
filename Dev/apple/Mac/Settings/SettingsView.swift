import AppKit
import Carbon.HIToolbox
import SelfEchoCore
import SelfEchoKit
import ServiceManagement
import SwiftUI

struct SettingsWindowRoot: View {
    let model: AppModel
    let actions: MacActions
    let startsInviting: Bool

    var body: some View {
        Group {
            if let store = model.store {
                HStack(spacing: 0) {
                    DeviceSettingsForm(store: store, model: model, actions: actions)
                        .frame(minWidth: 520, maxWidth: .infinity)
                    Divider()
                    PairingPane(store: store, startsInviting: startsInviting)
                        .frame(width: 340)
                }
            } else {
                ContentUnavailableView("selfEcho is not running", systemImage: "exclamationmark.triangle",
                                       description: Text("Settings are available once selfEcho has started."))
            }
        }
        .frame(minWidth: 860, minHeight: 560)
    }
}

/// Login and shortcut preferences belong to this Mac. The core owns the other settings.
struct DeviceSettingsForm: View {
    let store: SelfEchoStore
    let model: AppModel
    let actions: MacActions
    @State private var name = ""
    @State private var error: String?
    @State private var loginError: String?
    @State private var startsAtLogin = SMAppService.mainApp.status == .enabled
    @State private var reviewingRemoved = false
    @State private var reviewingRetention = false
    @State private var checkingRetention = false
    @State private var proposedDays: UInt32?
    @State private var expiring: UInt64 = 0
    /// The action whose shortcut the next key press sets.
    @State private var recording: ShortcutAction?
    /// Why the last key pressed while recording cannot be a shortcut.
    @State private var refusedKey: String?
    @State private var keyMonitor: Any?
    @Environment(\.controlActiveState) private var activeState

    private static let gigabyte: UInt64 = 1_000_000_000
    private static let megabyte: UInt64 = 1_000_000

    var body: some View {
        if let settings = store.settings {
            Form {
                Section("This device") {
                    TextField("Name", text: $name, prompt: Text(settings.name))
                        .onSubmit { change { $0.name = name.trimmingCharacters(in: .whitespaces) } }
                        .onAppear { name = settings.name }
                    LabeledContent {
                        HStack {
                            Text((settings.folder as NSString).abbreviatingWithTildeInPath)
                                .font(.body.monospaced())
                                .lineLimit(1)
                                .truncationMode(.middle)
                            Button("Change…") { chooseFolder(settings.folder) }
                                .buttonBorderShape(.capsule)
                        }
                    } label: {
                        Text("Folder")
                        Text("Everything you receive is saved here under its own name.")
                    }
                    HStack {
                        Button(store.isPaused ? "Resume receiving" : "Pause receiving") { actions.togglePause() }
                        Button("Quit selfEcho") { NSApp.terminate(nil) }
                    }
                    Toggle("Save images and files automatically", isOn: binding(\.saveFiles))
                    if settings.saveFiles {
                        Picker("Only files up to", selection: binding(\.saveLimit)) {
                            ForEach(options([100, 500, 1000, 5000].map { $0 * Self.megabyte }, current: settings.saveLimit), id: \.self) { value in
                                Text(Format.size(value)).tag(UInt64?.some(value))
                            }
                            Text("Any size").tag(UInt64?.none)
                        }
                    }
                    Toggle(isOn: Binding(get: { startsAtLogin }, set: setStartsAtLogin)) {
                        Text("Start at login")
                        Text(loginError ?? "Messages still arrive and notify while the window is closed.")
                            .foregroundStyle(loginError == nil ? Color.secondary : Color.red)
                    }
                }
                Section {
                    HStack(spacing: 20) {
                        launcher(.dock, "Dock")
                        launcher(.menuBar, "Menu bar")
                        launcher(.screenEdge, "Screen edge")
                    }
                    .toggleStyle(.checkbox)
                    if let error = model.launcherError {
                        Text(error).foregroundStyle(.red)
                    }
                } header: {
                    Text("Show selfEcho in one or more places")
                } footer: {
                    if model.launchers.locations.contains(.screenEdge) {
                        Text("Drag the icon to any edge. Drop files on it to send to all devices. Right-click for the menu.")
                    }
                }
                Section {
                    ForEach(ShortcutAction.allCases, id: \.self) { action in
                        ShortcutRow(
                            action: action,
                            shortcut: model.shortcuts[action],
                            isRecording: recording == action,
                            error: recording == action ? refusedKey : model.shortcutErrors[action],
                            onRecord: { record(action) },
                            onClear: { actions.setShortcut(action, to: nil) }
                        )
                    }
                    if let error = model.shortcutsError {
                        Text(error).foregroundStyle(.red)
                    }
                } header: {
                    HStack {
                        Text("Shortcuts")
                        Spacer()
                        Button("Reset defaults") {
                            stopRecording()
                            actions.resetShortcuts()
                        }
                        .buttonStyle(.borderless)
                        .font(.callout)
                    }
                }
                Section("Screenshots & OCR") {
                    Picker("Resolution", selection: Binding(
                        get: { model.screenshotSettings.scale },
                        set: { next in actions.updateScreenshotSettings { $0.scale = next } }
                    )) {
                        ForEach(ScreenshotScale.allCases, id: \.self) { scale in
                            Text(scale.title).tag(scale)
                        }
                    }
                    Picker("Image quality", selection: Binding(
                        get: { model.screenshotSettings.preset },
                        set: { next in actions.updateScreenshotSettings { try $0.applyPreset(next) } }
                    )) {
                        ForEach(ScreenshotPreset.allCases, id: \.self) { preset in
                            Text(preset.title).tag(preset)
                        }
                    }
                    if !model.screenshotSettings.isLossless {
                        LabeledContent {
                            HStack(spacing: 10) {
                                Slider(
                                    value: Binding(
                                        get: { Double(model.screenshotSettings.sliderQuality) },
                                        set: { value in actions.updateScreenshotSettings { try $0.setCustomQuality(UInt8(value.rounded())) } }
                                    ),
                                    in: Double(ScreenshotSettings.customQualities.lowerBound)...Double(ScreenshotSettings.customQualities.upperBound),
                                    step: 1
                                )
                                .frame(width: 140)
                                Text("\(model.screenshotSettings.sliderQuality)%")
                                    .font(.callout.monospacedDigit())
                                    .frame(width: 40, alignment: .trailing)
                            }
                        } label: {
                            Text("JPEG quality")
                        }
                    }
                    Toggle(isOn: Binding(
                        get: { model.screenshotSettings.autoOcrScreenshots },
                        set: { next in actions.updateScreenshotSettings { $0.autoOcrScreenshots = next } }
                    )) {
                        Text("Recognize text in screenshots automatically")
                        Text("Apple Vision reads Chinese and English offline. Text syncs with the image.")
                    }
                    Toggle(isOn: Binding(
                        get: { model.screenshotSettings.autoOcrPastedImages },
                        set: { next in actions.updateScreenshotSettings { $0.autoOcrPastedImages = next } }
                    )) {
                        Text("Also recognize pasted images")
                        Text("Recognize text when pasting an image from the clipboard.")
                    }
                    Toggle(isOn: Binding(
                        get: { model.screenshotSettings.autoOcrReceivedImages },
                        set: { next in actions.updateScreenshotSettings { $0.autoOcrReceivedImages = next } }
                    )) {
                        Text("Recognize text in received images")
                        Text("When an original arrives without text, read it offline and sync the text with the image. For older images, right-click and choose Recognize text.")
                    }
                    if let error = model.screenshotSettingsError {
                        Text(error).foregroundStyle(.red)
                    }
                }
                Section {
                    Picker(selection: binding(\.fileDays)) {
                        ForEach(options([7, 14, 30, 60, 90], current: settings.fileDays), id: \.self) { days in
                            Text("\(days) days").tag(UInt32?.some(days))
                        }
                        Text("Never").tag(UInt32?.none)
                    } label: {
                        Text("Remove files from this Mac after")
                        Text("Files you keep or have edited are never removed.")
                    }
                    Picker(selection: binding(\.folderLimit)) {
                        ForEach(options([5, 10, 20, 50, 100].map { $0 * Self.gigabyte }, current: settings.folderLimit), id: \.self) { bytes in
                            Text(Format.size(bytes)).tag(UInt64?.some(bytes))
                        }
                        Text("No limit").tag(UInt64?.none)
                    } label: {
                        Text("Keep the folder under")
                        Text("When it fills up, the oldest files go first.")
                    }
                    Picker(selection: Binding(get: { settings.messageDays }, set: reviewRetention)) {
                        ForEach(options([30, 90, 180, 365, 730], current: settings.messageDays), id: \.self) { days in
                            Text(Self.messageDays(days)).tag(UInt32?.some(days))
                        }
                        Text("Forever").tag(UInt32?.none)
                    } label: {
                        Text("Keep messages for")
                        Text("The same on every device. Previews and text in images stay with the message.")
                    }
                    .disabled(checkingRetention)
                    .confirmationDialog("Shorten message history on every device?", isPresented: $reviewingRetention, titleVisibility: .visible) {
                        if let days = proposedDays {
                            Button("Keep for \(Self.messageDays(days))", role: .destructive) {
                                change { $0.messageDays = days }
                            }
                        }
                        Button("Cancel", role: .cancel) {}
                    } message: {
                        Text("\(Format.messageCount(Int(expiring))) visible on this Mac would expire now. Other devices may have different counts. Kept messages stay. Expired messages cannot be restored.")
                    }
                    LabeledContent {
                        Button("Review") { reviewingRemoved = true }
                            .buttonBorderShape(.capsule)
                            .disabled(store.removedFiles.isEmpty)
                    } label: {
                        Text("Recently removed")
                        Text(removedSummary)
                    }
                } header: {
                    VStack(alignment: .leading, spacing: 6) {
                        HStack {
                            Text("Automatic cleanup")
                            Spacer()
                            if let totals = store.totals {
                                let used = Format.size(totals.folderBytes)
                                Text(settings.folderLimit.map { "\(used) of \(Format.size($0)) used" } ?? "\(used) used")
                                    .foregroundStyle(.secondary)
                                    .fontWeight(.regular)
                            }
                        }
                        if let totals = store.totals, let limit = settings.folderLimit, limit > 0 {
                            ProgressView(value: min(1, Double(totals.folderBytes) / Double(limit)))
                                .accessibilityLabel("Space used")
                        }
                    }
                }
                if let error {
                    Section {
                        ErrorLine(text: error, placement: .inline) { self.error = nil }
                    }
                }
            }
            .formStyle(.grouped)
            .sheet(isPresented: $reviewingRemoved) {
                RecentlyRemovedSheet(store: store)
            }
            .onChange(of: activeState) { _, state in
                if state != .key { stopRecording() }
            }
            .onDisappear { stopRecording() }
        } else {
            ProgressView()
        }
    }

    /// While recording, selfEcho's own shortcuts are off so that pressing one sets it again.
    private func record(_ action: ShortcutAction) {
        let again = recording == action
        stopRecording()
        guard !again else { return }
        recording = action
        actions.setRecordingShortcut(true)
        keyMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
            if event.keyCode == UInt16(kVK_Escape) {
                stopRecording()
                return nil
            }
            let key = ShortcutKey(event: event)
            if let problem = key.problem {
                refusedKey = problem
                NSSound.beep()
                return nil
            }
            stopRecording()
            actions.setShortcut(action, to: key)
            return nil
        }
    }

    private func stopRecording() {
        if let keyMonitor {
            NSEvent.removeMonitor(keyMonitor)
            self.keyMonitor = nil
        }
        guard recording != nil else { return }
        recording = nil
        refusedKey = nil
        actions.setRecordingShortcut(false)
    }

    private func launcher(_ location: MacLaunchers.Location, _ title: String) -> some View {
        Toggle(title, isOn: Binding(
            get: { model.launchers.locations.contains(location) },
            set: { actions.setLauncher(location, enabled: $0) }
        ))
        .disabled(!model.launchers.canToggle(location))
    }

    private var removedSummary: String {
        guard let totals = store.totals, totals.removedFiles > 0 else { return "Nothing was removed lately." }
        let count = totals.removedFiles == 1 ? "1 file" : "\(totals.removedFiles) files"
        return "\(count), \(Format.size(totals.removedBytes)). Each can be put back for 7 days."
    }

    private static func messageDays(_ days: UInt32) -> String {
        switch days {
        case 30: "1 month"
        case 90: "3 months"
        case 180: "6 months"
        case 365: "1 year"
        case 730: "2 years"
        default: "\(days) days"
        }
    }

    /// The offered values, plus the current one when it was set to something else.
    private func options<T: Comparable>(_ values: [T], current: T?) -> [T] {
        guard let current, !values.contains(current) else { return values }
        return (values + [current]).sorted()
    }

    private func reviewRetention(_ days: UInt32?) {
        guard let current = store.settings, days != current.messageDays else { return }
        guard let days, current.messageDays.map({ days < $0 }) ?? true else {
            change { $0.messageDays = days }
            return
        }
        checkingRetention = true
        Task {
            defer { checkingRetention = false }
            do {
                expiring = try await store.expiringCount(days: days)
                proposedDays = days
                reviewingRetention = true
            } catch { self.error = userMessage(for: error) }
        }
    }

    private func binding<T>(_ keyPath: WritableKeyPath<DeviceSettings, T>) -> Binding<T> {
        Binding {
            store.settings![keyPath: keyPath]
        } set: { value in
            change { $0[keyPath: keyPath] = value }
        }
    }

    private func change(_ edit: (inout DeviceSettings) -> Void) {
        guard var settings = store.settings else { return }
        edit(&settings)
        guard settings != store.settings else { return }
        do {
            try store.changeSettings(settings)
            error = nil
        } catch {
            self.error = userMessage(for: error)
        }
    }

    private func chooseFolder(_ current: String) {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.canCreateDirectories = true
        panel.directoryURL = URL(filePath: current)
        panel.prompt = "Choose"
        panel.message = "Files you receive from now on are saved here. Files already saved stay where they are."
        guard panel.runModal() == .OK, let url = panel.url else { return }
        change { $0.folder = url.path(percentEncoded: false) }
    }

    private func setStartsAtLogin(_ on: Bool) {
        do {
            if on {
                try SMAppService.mainApp.register()
            } else {
                try SMAppService.mainApp.unregister()
            }
            loginError = nil
        } catch {
            loginError = "Could not change this. \(error.localizedDescription)"
        }
        startsAtLogin = SMAppService.mainApp.status == .enabled
    }
}

private struct ShortcutRow: View {
    let action: ShortcutAction
    let shortcut: ShortcutKey?
    let isRecording: Bool
    let error: String?
    let onRecord: () -> Void
    let onClear: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            LabeledContent {
                HStack(spacing: 6) {
                    Button(isRecording ? "Press keys…" : (shortcut?.displayString ?? "Not set"), action: onRecord)
                        .buttonStyle(.bordered)
                        .buttonBorderShape(.capsule)
                        .font(.body.monospaced())
                        .tint(isRecording ? .accentColor : nil)
                    if shortcut != nil && !isRecording {
                        Button(action: onClear) {
                            Image(systemName: "xmark")
                                .font(.caption.weight(.semibold))
                        }
                        .buttonStyle(.borderless)
                        .foregroundStyle(.secondary)
                        .help("Disable shortcut")
                        .accessibilityLabel("Disable \(action.title)")
                    }
                }
            } label: {
                Text(action.title)
                Text(subtitle)
            }
            if let error {
                Text(error)
                    .font(.callout)
                    .foregroundStyle(.red)
            }
        }
    }

    private var subtitle: String {
        switch action {
        case .toggleWindow: "Bring the window to the front, or hide it if already active."
        case .captureScreenshot: "Freeze the screen to select a region or window."
        }
    }
}

struct RecentlyRemovedSheet: View {
    let store: SelfEchoStore
    @State private var error: String?
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Recently removed")
                .font(.headline)
            Text("Cleanup removed these files from this Mac. Each can be put back until the date shown.")
                .foregroundStyle(.secondary)
            List(store.removedFiles, id: \.hash) { file in
                HStack {
                    VStack(alignment: .leading) {
                        Text(file.name)
                        Text("\(Format.size(file.size)). Put back until \(Format.moment(file.deletesAtMs))")
                            .font(.callout)
                            .foregroundStyle(.secondary)
                    }
                    Spacer()
                    Button("Put back") {
                        attempt($error) { try store.putBack(file.hash) }
                    }
                    .buttonStyle(.bordered)
                    .buttonBorderShape(.capsule)
                }
            }
            .frame(minHeight: 200)
            if let error {
                Text(error).foregroundStyle(.red)
            }
            HStack {
                Spacer()
                Button("Done") { dismiss() }
                    .buttonStyle(.glassProminent)
                    .buttonBorderShape(.capsule)
                    .keyboardShortcut(.defaultAction)
            }
        }
        .padding(20)
        .frame(width: 480, height: 380)
    }
}
