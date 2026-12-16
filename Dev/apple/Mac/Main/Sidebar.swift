import SelfEchoCore
import SelfEchoKit
import SwiftUI
import UniformTypeIdentifiers

/// All, then each other device. Each entry opens its conversation and takes dropped messages and
/// files for it.
struct Sidebar: View {
    let store: SelfEchoStore
    @Bindable var navigation: MainNavigation
    let actions: MacActions
    @State private var dropTarget: Conversation?

    var body: some View {
        List(selection: selection) {
            entry(.all) {
                Label(Format.conversationTitle(nil), systemImage: "bubble.left.and.bubble.right")
                    .padding(.vertical, 4)
            }
            if !store.otherDevices.isEmpty {
                Section("Devices") {
                    ForEach(store.otherDevices, id: \.id) { device in
                        entry(.with(device: device.id)) { DeviceRow(device: device) }
                    }
                }
            }
        }
        .listStyle(.sidebar)
        .scrollEdgeEffectStyle(.soft, for: .bottom)
        .safeAreaBar(edge: .bottom, spacing: 0) {
            Button {
                actions.addDevice()
            } label: {
                Label("Add a device", systemImage: "plus")
                    .frame(maxWidth: .infinity)
            }
            .buttonStyle(.glass)
            .buttonBorderShape(.capsule)
            .controlSize(.large)
            .padding(.horizontal, 12)
            .padding(.vertical, 10)
        }
    }

    private func entry(_ conversation: Conversation, @ViewBuilder label: () -> some View) -> some View {
        label()
            .frame(maxWidth: .infinity, alignment: .leading)
            .contentShape(.rect)
            .background {
                if dropTarget == conversation {
                    RoundedRectangle(cornerRadius: 8, style: .continuous)
                        .fill(Color.accentColor.opacity(0.2))
                        .strokeBorder(Color.accentColor, lineWidth: 1.5)
                        .padding(.horizontal, -6)
                        .padding(.vertical, -2)
                }
            }
            .onDrop(of: [.selfEchoMessages, .fileURL], delegate: ConversationDrop(
                conversation: conversation, store: store, actions: actions, target: $dropTarget
            ))
            .tag(conversation)
    }

    /// Clicking an entry leaves search, as a sidebar does.
    private var selection: Binding<Conversation?> {
        Binding {
            navigation.search.isEmpty ? store.timeline.conversation : nil
        } set: { conversation in
            guard let conversation else { return }
            navigation.search = ""
            Task { await store.show(conversation, filter: store.timeline.filter) }
        }
    }
}

/// Messages dragged onto an entry go to its conversation, except onto the one already open;
/// files from Finder go to it in any case.
struct ConversationDrop: DropDelegate {
    let conversation: Conversation
    let store: SelfEchoStore
    let actions: MacActions
    @Binding var target: Conversation?

    func validateDrop(info: DropInfo) -> Bool {
        if info.hasItemsConforming(to: [.selfEchoMessages]) {
            return conversation != store.timeline.conversation
        }
        return info.hasItemsConforming(to: [.fileURL])
    }

    func dropEntered(info: DropInfo) {
        target = conversation
    }

    func dropUpdated(info: DropInfo) -> DropProposal? {
        DropProposal(operation: .copy)
    }

    func dropExited(info: DropInfo) {
        if target == conversation { target = nil }
    }

    func performDrop(info: DropInfo) -> Bool {
        target = nil
        let conversation = conversation
        let actions = actions
        if let provider = info.itemProviders(for: [.selfEchoMessages]).first {
            _ = provider.loadTransferable(type: MessageTransfer.self) { result in
                Task { @MainActor in
                    switch result {
                    case .success(let transfer): actions.forward(transfer.ids, to: conversation)
                    case .failure(let error): actions.report("Could not read the dragged messages. \(userMessage(for: error))")
                    }
                }
            }
            return true
        }
        DroppedFiles.load(info.itemProviders(for: [.fileURL])) { urls in actions.send(urls, to: conversation) }
        return true
    }
}

struct DeviceRow: View {
    let device: Device

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: Format.symbol(for: device.platform))
                .foregroundStyle(deviceColor(device.platform))
                .frame(width: 18)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(device.name)
                HStack(spacing: 5) {
                    Circle()
                        .fill(dotColor)
                        .frame(width: 7, height: 7)
                        .accessibilityHidden(true)
                    Text(Format.deviceStatus(device))
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }
            }
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .combine)
    }

    private var dotColor: Color {
        if device.online { return .green }
        return device.behind > 0 ? .orange : .gray
    }
}
