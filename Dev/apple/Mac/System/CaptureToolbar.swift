import SelfEchoCore
import SelfEchoKit
import SwiftUI

/// What the overlay on every display shows of one capture. Only the display's own backing scale
/// stays with its canvas.
@MainActor
@Observable
final class CaptureToolbarModel {
    enum Popover { case quality, text }

    enum TextMode: String, CaseIterable {
        case markdown = "Markdown"
        case plain = "Plain"
    }

    enum Recognition {
        case idle
        case running
        case done(OcrDocument)
        case failed(String)
    }

    enum Estimate {
        /// Not worked out, or being worked out, for the selection and settings now.
        case pending
        case bytes(Int)
        case failed(String)
    }

    var settings: ScreenshotSettings
    var estimate: Estimate = .pending
    var popover: Popover?
    var recognition: Recognition = .idle
    var textMode: TextMode = .markdown
    let otherDevices: [Device]
    let defaultConversation: Conversation

    init(settings: ScreenshotSettings, otherDevices: [Device], defaultConversation: Conversation) {
        self.settings = settings
        self.otherDevices = otherDevices
        self.defaultConversation = defaultConversation
    }

    var recognized: OcrDocument? {
        if case .done(let result) = recognition { return result }
        return nil
    }

    var recipient: String {
        switch defaultConversation {
        case .all: "everyone"
        case .with(let id): otherDevices.first { $0.id == id }?.name ?? "a device that left the group"
        }
    }
}

/// The floating bar under a selection, with its quality and recognized-text popovers.
struct CaptureToolbar: View {
    let controller: CaptureOverlayController
    let backingScale: CGFloat

    private var model: CaptureToolbarModel { controller.model }

    var body: some View {
        VStack(alignment: .trailing, spacing: 8) {
            switch model.popover {
            case .quality: qualityPopover
            case .text: textPopover
            case nil: EmptyView()
            }

            HStack(spacing: 6) {
                Button {
                    controller.toggle(.quality)
                } label: {
                    HStack(spacing: 5) {
                        Circle()
                            .fill(Color.green)
                            .frame(width: 6, height: 6)
                        Text(model.settings.shortLabel(backingScale: backingScale))
                            .font(.callout.monospacedDigit().weight(.medium))
                        Image(systemName: "chevron.down")
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                    }
                    .padding(.horizontal, 10)
                    .padding(.vertical, 6)
                }
                .buttonStyle(.borderless)

                Divider().frame(height: 18)

                Button { controller.toggle(.text) } label: {
                    Label("OCR / MD", systemImage: "text.viewfinder")
                        .font(.callout.weight(.medium))
                        .padding(.horizontal, 8)
                        .padding(.vertical, 6)
                }
                .buttonStyle(.borderless)

                Button { controller.copyImage() } label: {
                    Label("Copy", systemImage: "doc.on.doc")
                        .font(.callout.weight(.medium))
                        .padding(.horizontal, 8)
                        .padding(.vertical, 6)
                }
                .buttonStyle(.borderless)

                Divider().frame(height: 18)

                HStack(spacing: 0) {
                    Button {
                        controller.sendImage(to: model.defaultConversation)
                    } label: {
                        Label("Send to \(model.recipient)", systemImage: "arrow.up")
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .frame(maxWidth: 180)
                            .font(.callout.weight(.semibold))
                            .padding(.leading, 12)
                            .padding(.trailing, model.otherDevices.isEmpty ? 12 : 8)
                            .padding(.vertical, 6)
                    }
                    .buttonStyle(.borderedProminent)
                    .buttonBorderShape(.capsule)
                    .help("Send to \(model.recipient)")

                    if !model.otherDevices.isEmpty {
                        Menu {
                            Button("Everyone") { controller.sendImage(to: .all) }
                            Divider()
                            ForEach(model.otherDevices, id: \.id) { device in
                                Button(device.online ? "\(device.name) (online)" : device.name) {
                                    controller.sendImage(to: .with(device: device.id))
                                }
                            }
                        } label: {
                            Image(systemName: "chevron.down")
                                .font(.caption.weight(.semibold))
                                .padding(.horizontal, 6)
                                .padding(.vertical, 6)
                        }
                        .menuStyle(.borderlessButton)
                        .menuIndicator(.hidden)
                        .fixedSize()
                        .help("Send directly to a device")
                    }
                }

                Button { controller.close() } label: {
                    Image(systemName: "xmark")
                        .font(.callout.weight(.medium))
                        .foregroundStyle(.secondary)
                        .padding(6)
                }
                .buttonStyle(.borderless)
                .help("Cancel (Esc)")
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
            .glassEffect(.regular, in: .capsule)
        }
        .padding(4)
    }

    private var qualityPopover: some View {
        let shape = RoundedRectangle(cornerRadius: 16, style: .continuous)
        return VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("Screenshot quality")
                    .font(.headline)
                Spacer()
                switch model.estimate {
                case .pending:
                    ProgressView().controlSize(.mini)
                case .bytes(let bytes):
                    Text("~\(Format.size(UInt64(bytes)))")
                        .font(.callout.monospacedDigit())
                        .foregroundStyle(.secondary)
                case .failed:
                    EmptyView()
                }
            }
            if case .failed(let reason) = model.estimate {
                Text(reason)
                    .font(.callout)
                    .foregroundStyle(.red)
            }
            Picker("Resolution", selection: Binding(
                get: { model.settings.scale },
                set: { scale in controller.changeSettings { $0.scale = scale } }
            )) {
                ForEach(ScreenshotScale.allCases, id: \.self) { scale in
                    Text(scale.title).tag(scale)
                }
            }
            .pickerStyle(.segmented)

            Picker("Format", selection: Binding(
                get: { model.settings.preset },
                set: { preset in controller.changeSettings { try $0.applyPreset(preset) } }
            )) {
                ForEach(ScreenshotPreset.allCases, id: \.self) { preset in
                    Text(preset.title).tag(preset)
                }
            }

            VStack(alignment: .leading, spacing: 4) {
                HStack {
                    Text("JPEG quality")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                    Spacer()
                    Text(model.settings.isLossless ? "Lossless PNG" : "\(model.settings.sliderQuality)%")
                        .font(.callout.monospacedDigit())
                }
                Slider(
                    value: Binding(
                        get: { Double(model.settings.sliderQuality) },
                        set: { value in controller.adjustSettings { try $0.setCustomQuality(UInt8(value.rounded())) } }
                    ),
                    in: Double(ScreenshotSettings.customQualities.lowerBound)...Double(ScreenshotSettings.customQualities.upperBound),
                    step: 1
                )
            }
        }
        .padding(14)
        .frame(width: 280)
        .glassEffect(.regular, in: shape)
    }

    private var textPopover: some View {
        let shape = RoundedRectangle(cornerRadius: 16, style: .continuous)
        return VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("Recognized text")
                    .font(.headline)
                Spacer()
                Picker("", selection: Binding(get: { model.textMode }, set: { model.textMode = $0 })) {
                    ForEach(CaptureToolbarModel.TextMode.allCases, id: \.self) { mode in
                        Text(mode.rawValue).tag(mode)
                    }
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                .frame(width: 150)
            }

            switch model.recognition {
            case .idle, .running:
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Recognizing offline with Apple Vision…")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity, minHeight: 80)
            case .failed(let reason):
                Text(reason)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, alignment: .leading)
            case .done(let result):
                let shown = model.textMode == .markdown ? result.markdown : result.text
                ScrollView {
                    Text(shown)
                        .font(.system(.callout, design: .monospaced))
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .frame(maxHeight: 170)
                .padding(8)
                .background(.background.secondary, in: RoundedRectangle(cornerRadius: 10, style: .continuous))

                HStack(spacing: 8) {
                    Button("Copy Markdown") { controller.copyText(result.markdown) }
                        .buttonStyle(.borderedProminent)
                        .buttonBorderShape(.capsule)
                        .controlSize(.small)
                    Button("Copy text") { controller.copyText(result.text) }
                        .buttonStyle(.bordered)
                        .buttonBorderShape(.capsule)
                        .controlSize(.small)
                    Spacer()
                }
                Button("Send text to \(model.recipient)") { controller.sendText(shown) }
                    .buttonStyle(.borderless)
                    .font(.callout)
                    .lineLimit(1)
                    .truncationMode(.middle)
            }
        }
        .padding(14)
        .frame(width: 340)
        .glassEffect(.regular, in: shape)
    }
}
