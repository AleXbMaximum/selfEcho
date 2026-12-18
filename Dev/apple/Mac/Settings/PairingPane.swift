import CoreImage
import CoreImage.CIFilterBuiltins
import SelfEchoCore
import SelfEchoKit
import SwiftUI

/// Adding a device, from either side, and the devices already in the group.
struct PairingPane: View {
    enum Mode: Hashable {
        case invite
        case join
    }

    let store: SelfEchoStore
    let startsInviting: Bool
    @State private var mode = Mode.invite
    @State private var error: String?
    @State private var removing: Device?

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                Text("Add a device")
                    .font(.headline)
                Picker("Add a device", selection: $mode) {
                    Text("Show a code").tag(Mode.invite)
                    Text("Enter a code").tag(Mode.join)
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                switch mode {
                case .invite: InviteView(store: store, startsInviting: startsInviting)
                case .join: JoinView(store: store)
                }
                if !store.otherDevices.isEmpty {
                    Divider()
                    Text("Devices")
                        .font(.headline)
                    ForEach(store.otherDevices, id: \.id) { device in
                        HStack {
                            Image(systemName: Format.symbol(for: device.platform))
                                .foregroundStyle(deviceColor(device.platform))
                                .frame(width: 20)
                                .accessibilityHidden(true)
                            VStack(alignment: .leading, spacing: 3) {
                                Text(device.name)
                                Text(verbatim: Format.deviceDetails(device))
                                    .font(.caption.monospacedDigit())
                                    .foregroundStyle(.secondary)
                            }
                            Spacer()
                            Button("Remove", role: .destructive) {
                                error = nil
                                removing = device
                            }
                            .buttonStyle(.borderless)
                            .foregroundStyle(.red)
                            .accessibilityLabel("Remove \(device.name)")
                            .accessibilityHint(Format.deviceDetails(device))
                        }
                        .padding(.vertical, 4)
                        Divider()
                    }
                }
                if let error {
                    Text(error).foregroundStyle(.red)
                }
            }
            .padding(24)
        }
        .onChange(of: mode) { _, new in
            if new == .join { store.stopInviting() }
        }
        .confirmDeviceRemoval($removing, from: store) { error = $0 }
    }
}

extension View {
    func confirmDeviceRemoval(
        _ removing: Binding<Device?>, from store: SelfEchoStore, onError: @escaping (String) -> Void
    ) -> some View {
        let device = removing.wrappedValue
        return confirmationDialog(
            "Remove \(device?.name ?? "") from the group?",
            isPresented: Binding(get: { removing.wrappedValue != nil }, set: { if !$0 { removing.wrappedValue = nil } }),
            titleVisibility: .visible,
            presenting: device
        ) { device in
            Button("Remove", role: .destructive) {
                do { try store.removeDevice(device.id) }
                catch { onError(userMessage(for: error)) }
            }
        } message: { device in
            Text("\(Format.deviceDetails(device))\n\nIt will stop syncing with the group. Existing messages and files will stay. You can pair it again with a new code.")
        }
        .onChange(of: store.otherDevices.map(\.id)) { _, ids in
            if let device, !ids.contains(device.id) { removing.wrappedValue = nil }
        }
    }
}

struct InviteView: View {
    let store: SelfEchoStore
    let startsInviting: Bool
    @State private var error: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if let invitation = store.invitation {
                let cardShape = RoundedRectangle(cornerRadius: SelfEchoMetrics.cardRadius, style: .continuous)
                VStack(spacing: 12) {
                    if let code = QRCode.image(for: invitation.link) {
                        Image(decorative: code, scale: 1)
                            .interpolation(.none)
                            .resizable()
                            .frame(width: 170, height: 170)
                            .padding(10)
                            .background(.white, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                            .accessibilityLabel("QR code to join")
                    }
                    Text(Self.spaced(invitation.code))
                        .font(.system(size: 28, weight: .medium, design: .monospaced))
                        .textSelection(.enabled)
                        .accessibilityLabel("Code \(invitation.code.map(String.init).joined(separator: " "))")
                    TimelineView(.periodic(from: .now, by: 1)) { context in
                        Text(Self.timeLeft(until: invitation.endsAtMs, now: context.date))
                            .font(.callout)
                            .foregroundStyle(.secondary)
                            .monospacedDigit()
                    }
                }
                .frame(maxWidth: .infinity)
                .padding(20)
                .background(.background.secondary, in: cardShape)
                .overlay(cardShape.strokeBorder(.primary.opacity(0.08), lineWidth: 0.5))
                Text("On iPhone, scan the code. On a computer, type the six digits. Pairing one device introduces it to all the others.")
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                if let address = invitation.address {
                    Text("If the other device does not find this one, type this address there: \(address)")
                        .foregroundStyle(.secondary)
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Button("Stop showing the code") { store.stopInviting() }
                    .buttonStyle(.glass)
                    .buttonBorderShape(.capsule)
            } else {
                if let outcome = store.invitationOutcome {
                    Text(outcome)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Text("Show a code here, then scan it with your iPhone or type it on your other computer.")
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                Button("Show a code") { invite() }
                    .buttonStyle(.glassProminent)
                    .buttonBorderShape(.capsule)
            }
            if let error {
                Text(error).foregroundStyle(.red)
            }
        }
        .onAppear {
            if startsInviting && store.invitation == nil { invite() }
        }
    }

    private func invite() {
        attempt($error) { try store.invite() }
    }

    static func spaced(_ code: String) -> String {
        guard code.count == 6 else { return code }
        return "\(code.prefix(3)) \(code.suffix(3))"
    }

    static func timeLeft(until endMs: Int64, now: Date) -> String {
        let seconds = max(0, Int((Format.date(endMs).timeIntervalSince(now)).rounded(.up)))
        return String(format: "Ends in %d:%02d", seconds / 60, seconds % 60)
    }
}

struct JoinView: View {
    let store: SelfEchoStore
    @State private var target: String?
    @State private var code = ""
    @State private var address = ""
    @State private var joining = false
    @State private var error: String?
    @State private var joined: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("On the device that is already in the group, open Add a device and show a code.")
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            let inviting = store.nearby.filter(\.isInviting)
            if inviting.isEmpty {
                Label("Looking for devices showing a code…", systemImage: "antenna.radiowaves.left.and.right")
                    .foregroundStyle(.secondary)
            } else {
                Picker("Join", selection: $target) {
                    ForEach(inviting, id: \.id) { device in
                        Text(device.name).tag(String?.some(device.id))
                    }
                    Text("A device at an address").tag(String?.none)
                }
                .pickerStyle(.radioGroup)
            }
            if target == nil {
                TextField("Address, such as 192.168.1.20", text: $address)
                    .textFieldStyle(.roundedBorder)
            }
            TextField("Six digits", text: $code)
                .textFieldStyle(.roundedBorder)
                .font(.body.monospacedDigit())
                .onSubmit(join)
            if invalid { Text("Enter six digits. Spaces and full-width digits are accepted.") }
            HStack {
                Button("Join", action: join)
                    .buttonStyle(.glassProminent)
                    .buttonBorderShape(.capsule)
                    .disabled(!canJoin)
                if joining {
                    ProgressView().controlSize(.small)
                    Text("Joining…").foregroundStyle(.secondary)
                }
            }
            if let joined {
                Text(joined)
            }
            if let error {
                Text(error).foregroundStyle(.red)
            }
        }
        .onAppear {
            target = store.nearby.first(where: \.isInviting)?.id
        }
    }

    private var digits: String {
        code.folding(options: .widthInsensitive, locale: nil).filter { !$0.isWhitespace }
    }

    private var invalid: Bool {
        digits.count > 6 || digits.contains { !$0.isASCII || !$0.isNumber }
    }

    private var canJoin: Bool {
        !joining && !invalid && digits.count == 6 && (target != nil || !address.trimmingCharacters(in: .whitespaces).isEmpty)
    }

    private func join() {
        guard canJoin else { return }
        joining = true
        error = nil
        let target = target
        let address = address.trimmingCharacters(in: .whitespaces)
        let digits = digits
        Task {
            do {
                let device = if let target {
                    try await store.join(nearby: target, code: digits)
                } else {
                    try await store.join(address: address, code: digits)
                }
                joined = "Joined \(device.name)'s group. Messages from the group arrive now."
                code = ""
            } catch {
                self.error = userMessage(for: error)
            }
            joining = false
        }
    }
}

enum QRCode {
    /// A sharp QR code, one pixel a module; the view scales it without smoothing.
    static func image(for text: String) -> CGImage? {
        let filter = CIFilter.qrCodeGenerator()
        filter.message = Data(text.utf8)
        filter.correctionLevel = "M"
        guard let output = filter.outputImage else { return nil }
        return CIContext().createCGImage(output, from: output.extent)
    }
}
