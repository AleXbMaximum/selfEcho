import AppKit
import SelfEchoCore
import SelfEchoKit
import SwiftUI

/// The open conversation in the open filter, with the message field below it.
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
            .safeAreaBar(edge: .bottom, spacing: 0) {
                VStack(spacing: 0) {
                    if !navigation.selection.isEmpty {
                        SelectionBar(store: store, navigation: navigation, actions: actions)
                            .padding(.top, 8)
                            .transition(.move(edge: .bottom).combined(with: .opacity))
                    }
                    Composer(store: store, navigation: navigation, actions: actions)
                }
                .animation(.snappy(duration: 0.2), value: navigation.selection.isEmpty)
            }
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
                            .font(.caption.weight(.medium))
                            .foregroundStyle(.secondary)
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
            .scrollEdgeEffectStyle(.soft, for: .all)
            .defaultScrollAnchor(.bottom, for: .initialOffset)
            .defaultScrollAnchor(.bottom, for: .alignment)
            // Previews decode after the first layout and grow their messages; at the bottom the
            // view stays there, and scrolled up it stays where the user left it.
            .defaultScrollAnchor(atBottom ? .bottom : nil, for: .sizeChanges)
            .overlay {
                if timeline.isLoaded, timeline.messages.isEmpty, timeline.loadError == nil, !alone {
                    ContentUnavailableView(
                        Format.emptyTimeline(timeline.filter, with: store.device(of: timeline.conversation)?.name),
                        systemImage: FilterMenu.symbol(timeline.filter)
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

/// The chosen messages: how many, Send to, and a way to let go of them, which Escape also is.
private struct SelectionBar: View {
    let store: SelfEchoStore
    let navigation: MainNavigation
    let actions: MacActions

    var body: some View {
        let ids = store.timeline.messages.map(\.id).filter(navigation.selection.contains)
        HStack(spacing: 8) {
            Text("\(Format.messageCount(ids.count)) selected")
                .font(.callout.weight(.medium))
                .padding(.leading, 8)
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
            Button("Clear") { navigation.selection.clear() }
                .keyboardShortcut(.cancelAction)
                .help("Let go of the selected messages (Escape)")
        }
        .buttonBorderShape(.capsule)
        .padding(6)
        .glassEffect(.regular, in: .capsule)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Selected messages")
    }
}

struct FirstRunBanner: View {
    let actions: MacActions

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: SelfEchoMetrics.cardRadius, style: .continuous)
        HStack(alignment: .top, spacing: 14) {
            Image(systemName: "laptopcomputer.and.iphone")
                .font(.title)
                .foregroundStyle(.tint)
                .frame(width: 48, height: 48)
                .background(.tint.opacity(0.12), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 6) {
                Text("Only this Mac so far")
                    .font(.headline)
                Text("Add your other computers and your phone. Everything you send here then arrives on all of them, and messages already here go to them too.")
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                Button("Add a device") { actions.addDevice() }
                    .buttonStyle(.glassProminent)
                    .buttonBorderShape(.capsule)
                    .padding(.top, 4)
            }
        }
        .padding(18)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.background.secondary, in: shape)
        .overlay(shape.strokeBorder(.primary.opacity(0.08), lineWidth: 0.5))
    }
}
