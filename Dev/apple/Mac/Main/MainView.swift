import AppKit
import SelfEchoCore
import SelfEchoKit
import QuickLook
import Synchronization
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
    @State private var quickLookURL: URL?
    @State private var previewing: Message?
    @State private var playing: PlayingVideo?
    @State private var dropTargeted = false
    @State private var narrow = true
    @FocusState private var searchFocused: Bool

    var body: some View {
        NavigationSplitView {
            Sidebar(store: store, navigation: navigation, actions: actions)
                .navigationSplitViewColumnWidth(min: 200, ideal: 230, max: 300)
        } detail: {
            detail
                .onGeometryChange(for: Bool.self) { $0.size.width < 680 } action: { narrow = $0 }
                .navigationTitle(title)
                .navigationSubtitle(subtitle)
                .toolbar { toolbar }
        }
        .searchable(text: $navigation.search, placement: .toolbar, prompt: "Messages, files, text in images")
        .searchFocused($searchFocused)
        .onChange(of: navigation.searchFocus) { searchFocused = true }
        .quickLookPreview($quickLookURL)
        .sheet(item: $previewing) { message in
            MediaPreviewSheet(message: message, store: store)
        }
        .sheet(item: $playing) { video in
            VideoPlayerSheet(video: video)
        }
        .environment(\.cardHandlers, CardHandlers(
            reveal: { actions.reveal($0) },
            open: { open($0) },
            copy: { actions.copy($0) },
            forward: { actions.forward($0, to: $1) }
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
            if navigation.search.isEmpty || navigation.notice != nil {
                ConversationBar(store: store, navigation: navigation, actions: actions)
            }
        }
        .overlay {
            if dropTargeted {
                GlassDropOverlay(title: Format.sendPrompt(to: openDevice?.name))
            }
        }
        .onDrop(of: [.fileURL], isTargeted: $dropTargeted) { providers in
            let conversation = store.timeline.conversation
            DroppedFiles.load(providers) { urls in send(urls, to: conversation) }
            return true
        }
    }

    @ToolbarContentBuilder
    private var toolbar: some ToolbarContent {
        if !searching, let activity = store.activity {
            ToolbarItem(placement: .principal) {
                ActivityStatus(activity: activity, paused: store.isPaused, compact: narrow)
            }
            .sharedBackgroundVisibility(.hidden)
        }
        ToolbarItemGroup(placement: .primaryAction) {
            if let totals = store.totals, let settings = store.settings {
                FolderMenu(space: Format.space(used: totals.folderBytes, limit: settings.folderLimit),
                           compact: narrow || searching || store.timeline.filter != .everything, actions: actions)
            }
            // The type filter applies to a conversation. Search spans all message types.
            if !searching {
                FilterMenu(store: store, compact: narrow)
            }
        }
    }

    private var searching: Bool {
        searchFocused || !navigation.search.isEmpty
    }

    private var openDevice: Device? {
        store.device(of: store.timeline.conversation)
    }

    private var title: String {
        if !navigation.search.isEmpty { return "Search" }
        return Format.conversationTitle(openDevice?.name)
    }

    private var subtitle: String {
        if searching, let activity = store.activity {
            return Format.activity(activity, paused: store.isPaused)
        }
        guard let device = openDevice else { return "" }
        return Format.deviceStatus(device)
    }

    /// An image large, or a video played; one whose file is not here shows its preview.
    private func open(_ message: Message) {
        guard case .file(let file) = message.content else { return }
        guard case .yes(let path) = file.here, FileManager.default.fileExists(atPath: path) else {
            if file.image != nil || file.video != nil { previewing = message }
            return
        }
        if file.kind == .video {
            playing = PlayingVideo(message: message, file: file, url: URL(filePath: path))
        } else {
            quickLookURL = URL(filePath: path)
        }
    }

    private func send(_ urls: [URL], to conversation: Conversation) {
        guard !urls.isEmpty else {
            actions.report("Only files can be dropped here.")
            return
        }
        Task {
            do {
                try await store.sendFiles(urls, to: conversation)
            } catch {
                actions.report(userMessage(for: error))
            }
        }
    }
}

private struct ActivityStatus: View {
    let activity: Activity
    let paused: Bool
    let compact: Bool

    var body: some View {
        let text = Format.activity(activity, paused: paused)
        HStack(spacing: 6) {
            ActivityIcon(activity: activity, paused: paused)
            Text(text)
                .font(.callout)
                .monospacedDigit()
                .lineLimit(2)
        }
        .foregroundStyle(.secondary)
        .frame(width: compact ? 124 : 208)
        .help(text)
        .accessibilityElement(children: .combine)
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

/// All, Images, Videos, PDFs or Other files of the open conversation.
struct FilterMenu: View {
    let store: SelfEchoStore
    /// Shows only the icon, filled while a type is chosen.
    var compact = false

    var body: some View {
        let filter = store.timeline.filter
        Menu {
            Picker("Show", selection: Binding(get: { filter }, set: show)) {
                ForEach(MainMenu.filters, id: \.self) { option in
                    Label(Format.filterName(option), systemImage: Self.symbol(option))
                        .badge(count(option))
                        .tag(option)
                }
            }
            .pickerStyle(.inline)
        } label: {
            if filter == .everything {
                Label("Type", systemImage: "line.3.horizontal.decrease.circle")
            } else if compact {
                Label(Format.filterName(filter), systemImage: "line.3.horizontal.decrease.circle.fill")
                    .labelStyle(.iconOnly)
            } else {
                Label(Format.filterName(filter), systemImage: "line.3.horizontal.decrease.circle.fill")
                    .labelStyle(.titleAndIcon)
            }
        }
        .menuIndicator(.hidden)
        .help("Show one type of message only")
    }

    private func show(_ filter: Filter) {
        Task { await store.show(store.timeline.conversation, filter: filter) }
    }

    /// The counts the core keeps are for All, so they show only there.
    private func count(_ filter: Filter) -> Int {
        guard store.timeline.conversation == .all, let totals = store.totals else { return 0 }
        let count: UInt64 = switch filter {
        case .everything: 0
        case .images: totals.images
        case .videos: totals.videos
        case .pdfs: totals.pdfs
        case .otherFiles: totals.otherFiles
        }
        return Int(clamping: count)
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

/// Collects the file URLs of dropped items, which the providers deliver on their own queues.
enum DroppedFiles {
    static func load(_ providers: [NSItemProvider], then deliver: @escaping @MainActor ([URL]) -> Void) {
        let urls = Collected()
        let group = DispatchGroup()
        for provider in providers where provider.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier) {
            group.enter()
            _ = provider.loadObject(ofClass: URL.self) { url, _ in
                if let url { urls.append(url) }
                group.leave()
            }
        }
        group.notify(queue: .main) {
            MainActor.assumeIsolated { deliver(urls.all) }
        }
    }

    private final class Collected: Sendable {
        private let urls = Mutex<[URL]>([])

        func append(_ url: URL) {
            urls.withLock { $0.append(url) }
        }

        var all: [URL] {
            urls.withLock { $0 }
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

/// What a drop or Send to did: a confirmation that goes by itself, or an error until dismissed.
struct NoticeView: View {
    let notice: Notice
    let dismiss: () -> Void

    var body: some View {
        if notice.isError {
            ErrorLine(text: notice.text, placement: .floating, dismiss: dismiss)
        } else {
            Label(notice.text, systemImage: "checkmark.circle.fill")
                .font(.callout.weight(.medium))
                .padding(.horizontal, 16)
                .padding(.vertical, 9)
                .glassEffect(.regular, in: .capsule)
                .task(id: notice.id) {
                    AccessibilityNotification.Announcement(notice.text).post()
                    try? await Task.sleep(for: .seconds(2.5))
                    if !Task.isCancelled { dismiss() }
                }
        }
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
