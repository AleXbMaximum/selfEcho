import AppKit
import SelfEchoCore
import SelfEchoKit
import SwiftUI

/// The open conversation in the open filter.
struct ChatView: View {
    let store: SelfEchoStore
    let navigation: MainNavigation
    let actions: MacActions

    var body: some View {
        let timeline = store.timeline
        TimelineScroll(store: store, navigation: navigation, actions: actions)
            // A new conversation or filter starts at its bottom, with nothing unseen.
            .id(TimelineKey(conversation: timeline.conversation, filter: timeline.filter))
            .environment(\.messageChoosing, choosing)
            .onChange(of: timeline.messages.map(\.id)) { _, shown in
                navigation.selection.keep(only: shown)
            }
    }

    /// Command-click and Shift-click choose messages; a drag or Send to then takes all of them.
    private var choosing: MessageChoosing {
        let store = store
        let navigation = navigation
        return MessageChoosing(
            isChosen: { navigation.selection.contains($0) },
            click: { message in
                let flags = NSEvent.modifierFlags
                let click = MessageSelection.Click(command: flags.contains(.command), shift: flags.contains(.shift))
                if click != .plain { NSApp.keyWindow?.makeFirstResponder(nil) }
                return navigation.selection.click(message.id, click, shown: store.timeline.messages.map(\.id))
            },
            carried: { message in
                navigation.selection.carried(from: message.id, shown: store.timeline.messages.map(\.id))
            }
        )
    }
}

private struct TimelineKey: Hashable {
    let conversation: Conversation
    let filter: Filter
}

/// The messages. It follows new ones while the user is at the bottom and stays put when they have
/// scrolled up, offering a way back down instead.
private struct TimelineScroll: View {
    let store: SelfEchoStore
    let navigation: MainNavigation
    let actions: MacActions
    @State private var atBottom = true
    @State private var unseen = 0
    /// Paging back waits until the first page has been shown from its bottom; otherwise the
    /// empty list's top would ask for older messages before the newest are in view.
    @State private var settled = false

    private static let bottomID = "bottom"

    var body: some View {
        let timeline = store.timeline
        let alone = store.devices.count == 1 && timeline.conversation == .all
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 14) {
                    if alone {
                        FirstRunBanner(actions: actions)
                    }
                    if timeline.hasOlder {
                        ProgressView()
                            .controlSize(.small)
                            .frame(maxWidth: .infinity)
                            .task(id: settled) {
                                if settled { loadOlder(proxy) }
                            }
                    }
                    if let error = timeline.loadError {
                        ErrorLine(text: error, placement: .inline) { timeline.loadError = nil }
                    }
                    ForEach(MessageGrouping.sections(timeline.messages)) { section in
                        Text(Format.day(section.dayMs))
                            .font(.system(size: 11, weight: .semibold))
                            .foregroundStyle(EchoInk.detail)
                            .padding(.horizontal, 12)
                            .padding(.vertical, 4)
                            .background(EchoInk.raised, in: .capsule)
                            .frame(maxWidth: .infinity)
                            .padding(.top, 6)
                        ForEach(section.groups) { group in
                            MessageGroupView(group: group, store: store, marksDirect: timeline.conversation == .all)
                        }
                    }
                    Color.clear
                        .frame(height: 1)
                        .id(Self.bottomID)
                }
                .padding(.horizontal, 20)
                .padding(.vertical, 16)
            }
            .scrollEdgeEffectStyle(.soft, for: .bottom)
            .defaultScrollAnchor(.bottom, for: .initialOffset)
            .defaultScrollAnchor(alone && timeline.messages.isEmpty ? .center : .bottom, for: .alignment)
            // Previews decode after the first layout and grow their messages; at the bottom the
            // view stays there, and scrolled up it stays where the user left it.
            .defaultScrollAnchor(atBottom ? .bottom : nil, for: .sizeChanges)
            .overlay {
                if timeline.isLoaded, timeline.messages.isEmpty, timeline.loadError == nil, !alone {
                    ContentUnavailableView(
                        Format.emptyTimeline(timeline.filter, with: store.device(of: timeline.conversation)?.name),
                        systemImage: FilterBar.symbol(timeline.filter)
                    )
                }
            }
            .onScrollGeometryChange(for: Bool.self) { geometry in
                geometry.visibleRect.maxY >= geometry.contentSize.height - 40
            } action: { _, isAtBottom in
                withAnimation(.snappy(duration: 0.2)) {
                    atBottom = isAtBottom
                }
                if isAtBottom { unseen = 0 }
            }
            .onScrollGeometryChange(for: CGFloat.self) { $0.contentInsets.bottom } action: { old, new in
                if settled, atBottom, new > old {
                    proxy.scrollTo(Self.bottomID, anchor: .bottom)
                }
            }
            .task(id: timeline.isLoaded) {
                guard timeline.isLoaded, !settled else { return }
                await Task.yield()
                proxy.scrollTo(Self.bottomID, anchor: .bottom)
                try? await Task.sleep(for: .milliseconds(150))
                settled = true
            }
            .onChange(of: timeline.messages.last?.id) { _, _ in
                guard let last = timeline.messages.last else { return }
                if atBottom || last.isMine {
                    withAnimation(.easeOut(duration: 0.2)) {
                        proxy.scrollTo(Self.bottomID, anchor: .bottom)
                    }
                } else {
                    unseen += 1
                }
            }
            .overlay(alignment: .bottomTrailing) {
                if !atBottom {
                    GlassJumpToLatestButton(unseen: unseen) {
                        withAnimation { proxy.scrollTo(Self.bottomID, anchor: .bottom) }
                    }
                    .keyboardShortcut(.downArrow, modifiers: .command)
                    .help("Go to the newest message")
                    .padding(.horizontal, 20)
                    .padding(.bottom, 12)
                }
            }
        }
    }

    /// Keeps the message that was first in view in the same place once older ones are above it.
    private func loadOlder(_ proxy: ScrollViewProxy) {
        let anchor = store.timeline.messages.first?.id
        Task {
            await store.loadOlder()
            if let anchor { proxy.scrollTo(anchor, anchor: .top) }
        }
    }
}

struct ConversationBar: View {
    let store: SelfEchoStore
    let navigation: MainNavigation
    let actions: MacActions
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        GlassEffectContainer(spacing: 8) {
            VStack(spacing: 10) {
                if navigation.search.isEmpty {
                    if !navigation.selection.isEmpty {
                        SelectionBar(store: store, navigation: navigation, actions: actions)
                            .glassEffectTransition(.materialize)
                    }
                    Composer(store: store, navigation: navigation, actions: actions, conversation: store.timeline.conversation)
                        .id(store.timeline.conversation)
                }
            }
            .padding(.vertical, 12)
        }
        .animation(reduceMotion ? nil : .snappy(duration: 0.2), value: navigation.selection.isEmpty)
    }
}

/// The chosen messages: how many, Send to, and a way to let go of them, which Escape also is.
private struct SelectionBar: View {
    let store: SelfEchoStore
    let navigation: MainNavigation
    let actions: MacActions

    var body: some View {
        let selected = store.timeline.messages.filter { navigation.selection.contains($0.id) }
        let ids = selected.map(\.id)
        HStack(spacing: 8) {
            Text("\(Format.messageCount(ids.count)) selected")
                .font(.callout.weight(.medium))
                .padding(.leading, 8)
            Divider().frame(height: 16)
            if let copy = AttachmentCopy.preferred(for: selected) {
                Button(copy.title) { actions.copyAttachment(copy) }
                    .help("\(copy.title) (⌘C)")
            }
            Menu("Send to") {
                ForEach(store.sendTargets, id: \.self) { target in
                    Button(Format.sendTarget(store.device(of: target)?.name)) {
                        actions.forward(ids, to: target)
                        navigation.selection.clear()
                    }
                }
            }
            .fixedSize()
            .disabled(store.sendTargets.isEmpty)
            Button("Clear selection", systemImage: "xmark.circle.fill") { navigation.selection.clear() }
                .labelStyle(.iconOnly)
                .foregroundStyle(.secondary)
                .keyboardShortcut(.cancelAction)
                .help("Let go of the selected messages (Escape)")
        }
        .buttonStyle(.borderless)
        .padding(8)
        .glassEffect(.regular, in: .capsule)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Selected messages")
    }
}

struct FirstRunBanner: View {
    let actions: MacActions

    var body: some View {
        ContentUnavailableView {
            Label("Only this Mac so far", systemImage: "laptopcomputer.and.iphone")
        } description: {
            Text("Add your other computers and your phone to share messages and files. They’ll also receive what you’ve already sent here.")
        } actions: {
            Button("Add a device", systemImage: "plus") { actions.addDevice() }
                .buttonStyle(.glassProminent)
                .buttonBorderShape(.capsule)
                .controlSize(.large)
        }
    }
}
