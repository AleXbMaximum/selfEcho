import SelfEchoCore
import SwiftUI

/// A sender's run of messages: their name and time above, or for this device, the time and
/// delivery below. Where every conversation shows, a direct message's line says whom it is for.
public struct MessageGroupView: View {
    let group: MessageGroup
    let store: SelfEchoStore
    let marksDirect: Bool

    public init(group: MessageGroup, store: SelfEchoStore, marksDirect: Bool) {
        self.group = group
        self.store = store
        self.marksDirect = marksDirect
    }

    public var body: some View {
        VStack(alignment: group.isMine ? .trailing : .leading, spacing: 6) {
            if !group.isMine {
                header
            }
            ForEach(Array(group.messages.enumerated()), id: \.element.id) { index, message in
                MessageView(message: message, store: store)
                if group.isMine, let footer = footer(message, isLast: index == group.messages.count - 1) {
                    Text(footer)
                        .font(.system(size: 11))
                        .foregroundStyle(EchoInk.detail)
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: group.isMine ? .trailing : .leading)
    }

    private var mark: String? {
        guard marksDirect, let first = group.messages.first else { return nil }
        return Format.directMark(first)
    }

    private var header: some View {
        let platform = store.devices.first { $0.id == group.from }?.platform
        return HStack(spacing: 6) {
            if let platform {
                Image(systemName: Format.symbol(for: platform))
                    .foregroundStyle(deviceColor(platform))
                    .accessibilityHidden(true)
            }
            Text(group.fromName)
                .fontWeight(.semibold)
            Text(Format.time(group.atMs))
                .foregroundStyle(EchoInk.detail)
            if let mark {
                Text(mark)
                    .foregroundStyle(EchoInk.detail)
            }
        }
        .font(.callout)
        #if !os(macOS)
        .foregroundStyle(deviceColor(platform))
        #endif
        .accessibilityElement(children: .combine)
    }

    private func footer(_ message: Message, isLast: Bool) -> String? {
        let delivery = Format.delivery(waitingFor: message.waitingFor, name: store.deviceName)
        guard isLast else { return delivery }
        let sent = [Format.time(message.atMs), mark].compactMap(\.self).joined(separator: ", ")
        return [sent, delivery].compactMap(\.self).joined(separator: ". ")
    }
}
