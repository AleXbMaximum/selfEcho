import SelfEchoCore
import SelfEchoKit
import SwiftUI
import UniformTypeIdentifiers

/// This device has no direct conversation, so only All and peers are drop targets.
struct Sidebar: View {
    let store: SelfEchoStore
    @Bindable var navigation: MainNavigation
    let actions: MacActions
    @State private var dropTarget: Conversation?

    var body: some View {
        List(selection: selection) {
            entry(.all) {
                Label(dropTarget == .all ? "Send to everyone" : Format.conversationTitle(nil), systemImage: "bubble.left.and.bubble.right")
                    .padding(.vertical, 4)
            }
            if !store.devices.isEmpty {
                Section("Devices") {
                    ForEach(store.devices, id: \.id) { device in
                        if device.isThis {
                            DeviceRow(device: device).selectionDisabled()
                        } else {
                            entry(.with(device: device.id)) {
                                HStack(spacing: 0) {
                                    DeviceRow(device: device, targeted: dropTarget == .with(device: device.id))
                                    Spacer(minLength: 4)
                                    Menu {
                                        deviceMenu(device)
                                    } label: {
                                        Image(systemName: "ellipsis")
                                            .frame(width: 22, height: 22)
                                            .contentShape(.rect)
                                    }
                                    .menuStyle(.borderlessButton)
                                    .menuIndicator(.hidden)
                                    .fixedSize()
                                    .help("Manage \(device.name)\n\(Format.deviceDetails(device))")
                                    .accessibilityLabel("Manage \(device.name)")
                                    .accessibilityHint(Format.deviceDetails(device))
                                }
                            }
                            .contextMenu { deviceMenu(device) }
                        }
                    }
                }
            }
        }
        .listStyle(.sidebar)
        .safeAreaBar(edge: .bottom, spacing: 0) {
            VStack(spacing: 10) {
                if store.isPaused {
                    PausedLine(store: store)
                }
                GlassEffectContainer(spacing: 8) {
                    HStack(spacing: 8) {
                        Button {
                            actions.addDevice()
                        } label: {
                            Label("Add a device", systemImage: "plus")
                                .frame(maxWidth: .infinity)
                        }
                        Button {
                            actions.openSettings()
                        } label: {
                            Label("Settings", systemImage: "gearshape")
                                .labelStyle(.iconOnly)
                        }
                        .buttonBorderShape(.circle)
                        .help("Settings")
                    }
                    .buttonStyle(.glass)
                    .buttonBorderShape(.capsule)
                    .controlSize(.large)
                }
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 10)
        }
    }

    @ViewBuilder
    private func deviceMenu(_ device: Device) -> some View {
        if let ip = device.ip {
            Button(device.online ? "Copy IP address" : "Copy last IP address") { actions.copy(ip) }
        }
        Button("Copy device ID") { actions.copy(device.id) }
        Divider()
        Button("Remove \(device.name) · \(device.id.prefix(8)) from group", systemImage: "minus.circle", role: .destructive) {
            do { try store.removeDevice(device.id) }
            catch { store.report(userMessage(for: error)) }
        }
        .help("Stop syncing this device. Existing messages and files stay.")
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
        if validateDrop(info: info) { target = conversation }
    }

    func dropUpdated(info: DropInfo) -> DropProposal? {
        DropProposal(operation: validateDrop(info: info) ? .copy : .forbidden)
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
        actions.drop(info.itemProviders(for: [.fileURL]), to: conversation)
        return true
    }
}

/// While paused, why messages wait, and the way to resume.
struct PausedLine: View {
    let store: SelfEchoStore
    @State private var error: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Label("Paused", systemImage: "pause.circle.fill")
                .font(.headline)
                .foregroundStyle(.primary, .orange)
            Text("Messages you send go out when you resume.")
                .font(.callout)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            Button("Resume", systemImage: "play.fill") {
                Task {
                    do {
                        try await store.setPaused(false)
                        error = nil
                    } catch {
                        self.error = userMessage(for: error)
                    }
                }
            }
            .buttonStyle(.bordered)
            .buttonBorderShape(.capsule)
            .controlSize(.small)
            if let error {
                Text(error)
                    .font(.caption)
                    .foregroundStyle(.red)
            }
        }
        .padding(.horizontal, 6)
        .padding(.vertical, 8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .contain)
    }
}

struct DeviceRow: View {
    let device: Device
    var targeted = false

    var body: some View {
        Label {
            VStack(alignment: .leading, spacing: 3) {
                Text(device.name)
                    .lineLimit(1)
                    .truncationMode(.middle)
                HStack(spacing: 5) {
                    Circle()
                        .fill(dotColor)
                        .frame(width: 7, height: 7)
                        .accessibilityHidden(true)
                    Text(targeted ? "Send · \(device.id.prefix(8))" : Format.deviceStatus(device))
                        .font(.callout)
                        .foregroundStyle(targeted ? Color.primary : Color.secondary)
                        .lineLimit(1)
                }
                Text(verbatim: Format.deviceIP(device))
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        } icon: {
            Image(systemName: Format.symbol(for: device.platform))
        }
        .tint(deviceColor(device.platform))
        .padding(.vertical, 4)
        .help("\(device.name)\n\(Format.deviceDetails(device))")
        .accessibilityElement(children: .combine)
    }

    private var dotColor: Color {
        if device.online { return .green }
        return device.behind > 0 ? .orange : .gray
    }
}
