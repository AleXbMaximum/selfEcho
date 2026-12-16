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
    @State private var detailWidth: CGFloat = 0
    @FocusState private var searchFocused: Bool

    var body: some View {
        NavigationSplitView {
            Sidebar(store: store, navigation: navigation, actions: actions)
                .navigationSplitViewColumnWidth(min: 200, ideal: 230, max: 300)
        } detail: {
            detail
                .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { detailWidth = $0 }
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
        .overlay {
            if dropTargeted {
                GlassDropOverlay(title: Format.sendPrompt(to: openDevice?.name))
            }
        }
        .overlay(alignment: .bottom) {
            if let notice = navigation.notice {
                NoticeView(notice: notice) { navigation.notice = nil }
                    .padding(.bottom, 84)
                    .transition(.move(edge: .bottom).combined(with: .opacity))
            }
        }
        .animation(.snappy(duration: 0.2), value: navigation.notice)
        .onDrop(of: [.fileURL], isTargeted: $dropTargeted) { providers in
            let conversation = store.timeline.conversation
            DroppedFiles.load(providers) { urls in send(urls, to: conversation) }
            return true
        }
    }

    @ToolbarContentBuilder
    private var toolbar: some ToolbarContent {
        ToolbarItem(placement: .principal) {
            GroupStatus(store: store, actions: actions, width: statusWidth)
        }
        ToolbarItem(placement: .primaryAction) {
            FilterMenu(store: store, compact: narrow)
        }
    }

    private var narrow: Bool {
        detailWidth < 640
    }

    /// What the toolbar leaves for the status once the title, the filter and search have their
    /// place, so that it shrinks before macOS moves it into the overflow menu. The sizes are the
    /// ones macOS 26 draws these items at.
    private var statusWidth: CGFloat {
        let titleInset: CGFloat = 40, titleMinimum: CGFloat = 128
        let iconButton: CGFloat = 46, labelledButtonInset: CGFloat = 54
        let collapsedSearch: CGFloat = 38, gaps: CGFloat = 40
        let heading = max(titleMinimum, Self.width(of: title, NSFont.boldSystemFont(ofSize: 13)),
                          Self.width(of: subtitle, NSFont.systemFont(ofSize: 11)))
        let filter = store.timeline.filter == .everything || narrow
            ? iconButton
            : labelledButtonInset + Self.width(of: Format.filterName(store.timeline.filter), NSFont.systemFont(ofSize: 13))
        return max(120, detailWidth - (titleInset + heading) - filter - collapsedSearch - gaps)
    }

    private static func width(of text: String, _ font: NSFont) -> CGFloat {
        ceil((text as NSString).size(withAttributes: [.font: font]).width)
    }

    private var openDevice: Device? {
        store.device(of: store.timeline.conversation)
    }

    private var title: String {
        if !navigation.search.isEmpty { return "Search" }
        return Format.conversationTitle(openDevice?.name)
    }

    private var subtitle: String {
        guard navigation.search.isEmpty, let device = openDevice else { return "" }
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

/// Whether data is moving and how much space selfEcho's files take, in the middle of the toolbar:
/// on one line where there is room, else on two smaller ones.
struct GroupStatus: View {
    /// The width below which the two parts go on two lines.
    static let oneLine: CGFloat = 340

    let store: SelfEchoStore
    let actions: MacActions
    /// The most the toolbar has room for. Text past it is cut short; the whole is in the tooltip.
    let width: CGFloat
    /// The width without cutting anything short.
    @State private var natural: CGFloat = 0

    var body: some View {
        let stacked = width < Self.oneLine
        // A toolbar item takes its ideal width, which a maximum alone does not lower.
        content(stacked: stacked)
            .frame(width: min(natural > 0 ? natural : width, width), alignment: stacked ? .leading : .center)
            .background {
                content(stacked: stacked)
                    .fixedSize()
                    .hidden()
                    .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { natural = $0 }
            }
    }

    private func content(stacked: Bool) -> some View {
        let layout = stacked
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 1))
            : AnyLayout(HStackLayout(spacing: 14))
        let side: CGFloat = stacked ? 11 : 16
        let spacing: CGFloat = stacked ? 4 : 6
        return layout {
            if let activity = store.activity {
                let text = Format.activity(activity, paused: store.isPaused)
                HStack(spacing: spacing) {
                    ActivityIcon(activity: activity, paused: store.isPaused, side: side)
                    Text(text)
                        .lineLimit(1)
                        .truncationMode(.tail)
                }
                .help(text)
                .accessibilityElement(children: .combine)
            }
            if let totals = store.totals, let settings = store.settings {
                let space = Format.space(used: totals.folderBytes, limit: settings.folderLimit)
                Menu {
                    Button("Open folder") { actions.openFolder() }
                    Button("Cleanup settings…") { actions.openSettings() }
                } label: {
                    HStack(spacing: spacing) {
                        Image(systemName: "internaldrive")
                            .frame(width: side)
                            .accessibilityHidden(true)
                        Text(space)
                            .lineLimit(1)
                    }
                }
                .menuStyle(.button)
                .buttonStyle(.plain)
                .menuIndicator(.hidden)
                .fixedSize()
                .help("Space selfEcho's files take in its folder")
                .accessibilityLabel("Space used: \(space)")
            }
        }
        .font(stacked ? .caption : .callout)
        .foregroundStyle(.secondary)
        .padding(.horizontal, stacked ? 10 : 12)
    }
}

/// A ring that fills as files move, or what the device is waiting for.
struct ActivityIcon: View {
    let activity: Activity
    let paused: Bool
    let side: CGFloat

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
        .frame(width: side, height: side)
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
