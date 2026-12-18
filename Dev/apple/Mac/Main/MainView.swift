import AppKit
import SelfEchoCore
import SelfEchoKit
import QuickLook
import SwiftUI
import UniformTypeIdentifiers

struct MainWindowRoot: View {
    let model: AppModel
    let actions: MacActions

    var body: some View {
        Group {
            switch model.phase {
            case .opening:
                ProgressView("Starting…")
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            case .failed(let message):
                ContentUnavailableView {
                    Label("selfEcho could not start", systemImage: "exclamationmark.triangle")
                } description: {
                    Text(message)
                        .textSelection(.enabled)
                }
            case .ready(let store):
                MainView(store: store, navigation: model.navigation, actions: actions)
            }
        }
        .frame(minWidth: 720, minHeight: 480)
    }
}

/// The one window: All and each other device on the left, the open conversation on the right.
struct MainView: View {
    let store: SelfEchoStore
    @Bindable var navigation: MainNavigation
    let actions: MacActions
    @State private var quickLookID: String?
    @State private var quickLookURL: URL?
    @State private var previewing: Message?
    @State private var inspecting: Message?
    @State private var playing: PlayingVideo?
    @State private var dropTargeted = false
    @State private var sidebarVisible = true
    @FocusState private var searchFocused: Bool

    var body: some View {
        HSplitView {
            if sidebarVisible {
                Sidebar(store: store, navigation: navigation, actions: actions)
                    .frame(minWidth: 228, idealWidth: 240, maxWidth: 300)
                    .background(Color.primary.opacity(0.035))
            }
            VStack(spacing: 0) {
                ConversationHeader(store: store, title: title, subtitle: subtitle,
                                   searching: !navigation.search.isEmpty, actions: actions)
                detail
            }
            .frame(minWidth: 410, maxWidth: .infinity, maxHeight: .infinity)
            .layoutPriority(1)
        }
        .navigationTitle("selfEcho")
        .toolbar {
            ToolbarItem(placement: .navigation) {
                Button("Toggle sidebar", systemImage: "sidebar.left") { sidebarVisible.toggle() }
                    .help("Toggle sidebar")
                    .keyboardShortcut("s", modifiers: [.command, .control])
            }
            ToolbarItem(placement: .principal) {
                if let activity = store.activity {
                    ActivityStatus(activity: activity, paused: store.isPaused)
                }
            }
            .sharedBackgroundVisibility(.hidden)
            ToolbarItem(placement: .primaryAction) {
                Button("Settings", systemImage: "gearshape") { actions.openSettings() }
                    .help("Settings")
            }
        }
        .toolbarBackgroundVisibility(.hidden, for: .windowToolbar)
        .searchable(text: $navigation.search, placement: .toolbar, prompt: "Search messages")
        .searchFocused($searchFocused)
        .onChange(of: navigation.searchFocus) { searchFocused = true }
        .onReceive(store.expirations) { ids in
            if let id = previewing?.id, ids.contains(id) { previewing = nil }
            if let id = inspecting?.id, ids.contains(id) { inspecting = nil }
            if let id = playing?.id, ids.contains(id) { playing = nil }
            if let id = quickLookID, ids.contains(id) { quickLookURL = nil }
        }
        .quickLookPreview($quickLookURL)
        .sheet(item: $previewing) { message in
            MediaPreviewSheet(message: message, store: store)
                .presentationBackground { WindowMaterial() }
        }
        .sheet(item: $inspecting) { message in
            ImageInspectorSheet(opened: message, store: store, actions: actions)
                .presentationBackground { WindowMaterial() }
        }
        .sheet(item: $playing) { video in
            VideoPlayerSheet(video: video)
                .presentationBackground { WindowMaterial() }
        }
        .environment(\.cardHandlers, CardHandlers(
            reveal: { actions.reveal($0) },
            open: { open($0) },
            copy: { actions.copy($0) },
            saveAs: { actions.saveAs($0) },
            copyAttachment: { actions.copyAttachment($0) },
            forward: { actions.forward($0, to: $1) },
            inspectOcr: { inspecting = $0 },
            recognizeText: { actions.recognizeText($0) }
        ))
        .onChange(of: store.timeline.conversation) { navigation.selection.clear() }
        .onChange(of: store.timeline.filter) { navigation.selection.clear() }
        .onChange(of: store.otherDevices.map(\.id)) { _, ids in
            // A removed device has no entry to show its conversation under.
            if case .with(let device) = store.timeline.conversation, !ids.contains(device) {
                Task { await store.show(.all, filter: store.timeline.filter) }
            }
        }
    }

    @ViewBuilder
    private var detail: some View {
        Group {
            if !navigation.search.isEmpty {
                SearchResultsView(store: store, words: navigation.search)
            } else {
                ChatView(store: store, navigation: navigation, actions: actions)
            }
        }
        .safeAreaBar(edge: .top, spacing: 0) {
            if !store.problems.isEmpty {
                ProblemBar(store: store)
            }
        }
        .safeAreaBar(edge: .bottom, spacing: 0) {
            if navigation.search.isEmpty {
                ConversationBar(store: store, navigation: navigation, actions: actions)
                    .windowBand(edge: .top)
            }
        }
        .overlay {
            if dropTargeted {
                GlassDropOverlay(title: dropPrompt)
            }
        }
        .onDrop(of: [.fileURL], isTargeted: $dropTargeted) { providers in
            let conversation = store.timeline.conversation
            actions.drop(providers, to: conversation)
            return true
        }
    }

    private var dropPrompt: String {
        switch store.timeline.conversation {
        case .all: return Format.sendPrompt(to: nil)
        case .with(let id):
            guard let device = openDevice else { return "Device no longer available" }
            return Format.sendPrompt(to: "\(device.name) · \(id.prefix(8))")
        }
    }

    private var openDevice: Device? {
        store.device(of: store.timeline.conversation)
    }

    private var title: String {
        if !navigation.search.isEmpty { return "Search" }
        return Format.conversationTitle(openDevice?.name)
    }

    private var subtitle: String {
        if !navigation.search.isEmpty { return "All conversations" }
        guard let device = openDevice else { return "" }
        return Format.deviceStatus(device)
    }

    /// An image large, or a video played; one whose file is not here shows its preview.
    private func open(_ message: Message) {
        guard case .file(let file) = message.content else { return }
        if file.kind == .pdf || file.kind == .other {
            actions.openFile(message.id)
            return
        }
        guard case .yes(let path) = file.here, FileManager.default.fileExists(atPath: path) else {
            if file.image != nil || file.video != nil { previewing = message }
            return
        }
        if file.kind == .video {
            playing = PlayingVideo(message: message, file: file, url: URL(filePath: path))
        } else {
            quickLookID = message.id
            quickLookURL = URL(filePath: path)
        }
    }

}

private struct ActivityStatus: View {
    let activity: Activity
    let paused: Bool

    var body: some View {
        let text = Format.activity(activity, paused: paused)
        HStack(spacing: 6) {
            ActivityIcon(activity: activity, paused: paused)
            ViewThatFits(in: .horizontal) {
                Text(text).fixedSize()
                if paused { Text("Paused") }
                else if activity.receiving.files + activity.sending.files > 0 {
                    Text("Transferring files")
                } else {
                    Text("\(activity.undelivered) waiting")
                }
            }
            .font(.callout)
            .monospacedDigit()
            .lineLimit(1)
        }
        .foregroundStyle(EchoInk.detail)
        .frame(maxWidth: 150)
        .padding(.horizontal, 12)
        .padding(.vertical, 4)
        .glassEffect(.regular, in: .capsule)
        .help(text)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(text)
    }
}

private struct FolderMenu: View {
    let space: String
    let compact: Bool
    let actions: MacActions

    var body: some View {
        Menu {
            Text(space)
            Divider()
            Button("Open folder", systemImage: "folder") { actions.openFolder() }
            Button("Cleanup settings…", systemImage: "gearshape") { actions.openSettings() }
        } label: {
            if compact {
                Label("Folder", systemImage: "folder")
                    .labelStyle(.iconOnly)
            } else {
                Label(space, systemImage: "folder")
                    .labelStyle(.titleAndIcon)
            }
        }
        .menuIndicator(.hidden)
        .help("selfEcho folder, \(space)")
        .accessibilityLabel("selfEcho folder")
        .accessibilityValue(space)
    }
}

/// A ring that fills as files move, or what the device is waiting for.
struct ActivityIcon: View {
    let activity: Activity
    let paused: Bool

    var body: some View {
        let moving = activity.receiving.totalBytes + activity.sending.totalBytes
        Group {
            if paused {
                Image(systemName: "pause.circle")
            } else if activity.receiving.files + activity.sending.files > 0, moving > 0 {
                let done = activity.receiving.doneBytes + activity.sending.doneBytes
                ProgressView(value: Double(done), total: Double(moving))
                    .progressViewStyle(.circular)
                    .controlSize(.mini)
                    .tint(.accentColor)
            } else if activity.receiving.files + activity.sending.files > 0 {
                Image(systemName: "arrow.up.arrow.down.circle")
            } else if activity.undelivered > 0 {
                Image(systemName: "clock")
            } else {
                Image(systemName: "checkmark.circle")
            }
        }
        .frame(width: 16, height: 16)
        .accessibilityHidden(true)
    }
}

private struct ConversationHeader: View {
    let store: SelfEchoStore
    let title: String
    let subtitle: String
    let searching: Bool
    let actions: MacActions

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 10) {
                Text(title)
                    .font(.headline)
                    .truncationMode(.middle)
                if !subtitle.isEmpty {
                    Text(subtitle).font(.callout).foregroundStyle(EchoInk.detail)
                }
                Spacer(minLength: 0)
                if let totals = store.totals, let settings = store.settings {
                    let space = Format.space(used: totals.folderBytes, limit: settings.folderLimit)
                    ViewThatFits(in: .horizontal) {
                        FolderMenu(space: space, compact: false, actions: actions).fixedSize()
                        FolderMenu(space: space, compact: true, actions: actions).labelStyle(.iconOnly)
                    }
                    .frame(maxWidth: 180, alignment: .trailing)
                    .buttonStyle(.glass)
                    .buttonBorderShape(.capsule)
                }
            }
            .lineLimit(1)
            if !searching { FilterBar(store: store) }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 9)
        .windowBand(edge: .bottom)
    }
}

/// Counts describe all conversations, never the open peer alone.
struct FilterBar: View {
    let store: SelfEchoStore
    @Environment(\.appearsActive) private var appearsActive

    var body: some View {
        ViewThatFits(in: .horizontal) {
            options(labels: true, counts: true)
            options(labels: true, counts: false)
            options(labels: false, counts: false)
        }
    }

    private func options(labels: Bool, counts: Bool) -> some View {
        GlassEffectContainer(spacing: 4) {
            HStack(spacing: 6) {
                ForEach(MainMenu.filters, id: \.self) { option in
                    let selected = store.timeline.filter == option
                    let total = count(option)
                    Button {
                        Task { await store.show(store.timeline.conversation, filter: option) }
                    } label: {
                        HStack(spacing: 5) {
                            Image(systemName: Self.symbol(option))
                            if labels { Text(Format.filterName(option)) }
                            if counts, let total { Text(total.formatted()).monospacedDigit() }
                        }
                        .font(.system(size: 12, weight: selected ? .semibold : .medium))
                        .foregroundStyle(selected && appearsActive ? Color.white : Color.primary)
                        .padding(.horizontal, labels ? 10 : 14)
                        .frame(height: 26)
                        .contentShape(.capsule)
                        .glassEffect(selected ? .regular.tint(Color(red: 0.03, green: 0.36, blue: 0.70)).interactive() : .regular.interactive(),
                                     in: .capsule)
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(Format.filterName(option))
                    .accessibilityValue(total?.formatted() ?? "")
                    .accessibilityAddTraits(selected ? .isSelected : [])
                    .help(Format.filterName(option))
                }
            }
            .fixedSize()
        }
    }

    private func count(_ filter: Filter) -> UInt64? {
        guard store.timeline.conversation == .all, let totals = store.totals else { return nil }
        return switch filter {
        case .everything: nil
        case .images: totals.images
        case .videos: totals.videos
        case .pdfs: totals.pdfs
        case .otherFiles: totals.otherFiles
        }
    }

    static func symbol(_ filter: Filter) -> String {
        switch filter {
        case .everything: "tray.full"
        case .images: "photo"
        case .videos: "film"
        case .pdfs: "doc.richtext"
        case .otherFiles: "doc"
        }
    }
}

extension Message: @retroactive Identifiable {}

/// A problem in words for the user, with a way to dismiss it.
struct ErrorLine: View {
    let text: String
    var placement: GlassNoticeBanner.Placement = .inline
    let dismiss: () -> Void

    var body: some View {
        GlassNoticeBanner(text: text, placement: placement, dismiss: dismiss)
            .padding(.horizontal, placement == .floating ? 16 : 0)
    }
}

/// `Event::Problem`, each until dismissed.
struct ProblemBar: View {
    let store: SelfEchoStore

    var body: some View {
        GlassEffectContainer(spacing: 8) {
            VStack(spacing: 8) {
                ForEach(store.problems) { problem in
                    ErrorLine(text: problem.text, placement: .floating) { store.dismiss(problem) }
                }
            }
            .padding(.vertical, 8)
        }
    }
}
