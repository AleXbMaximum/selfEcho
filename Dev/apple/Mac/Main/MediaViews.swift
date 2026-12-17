import AVKit
import SelfEchoCore
import SelfEchoKit
import SwiftUI

/// A video whose file is here, playing in the app.
struct PlayingVideo: Identifiable {
    /// The message's id.
    let id: String
    let name: String
    let url: URL
    /// Width over height as it plays; `nil` for a video its sender could not read.
    let aspect: CGFloat?

    init(message: Message, file: FileCard, url: URL) {
        id = message.id
        name = file.name
        self.url = url
        aspect = file.video.flatMap { $0.width > 0 && $0.height > 0 ? CGFloat($0.width) / CGFloat($0.height) : nil }
    }
}

struct VideoPlayerSheet: View {
    let video: PlayingVideo
    @State private var player: AVPlayer
    @Environment(\.dismiss) private var dismiss

    init(video: PlayingVideo) {
        self.video = video
        _player = State(initialValue: AVPlayer(url: video.url))
    }

    var body: some View {
        VStack(spacing: 0) {
            PlayerView(player: player)
                .frame(width: size.width, height: size.height)
                .accessibilityLabel("Video \(video.name)")
            HStack(spacing: 12) {
                Text(video.name)
                    .font(.headline)
                    .lineLimit(1)
                    .truncationMode(.middle)
                Spacer()
                Button("Done") { dismiss() }
                    .buttonStyle(.glass)
                    .buttonBorderShape(.capsule)
                    .keyboardShortcut(.cancelAction)
            }
            .padding(14)
        }
        .onAppear { player.play() }
        .onDisappear { player.pause() }
    }

    /// Fits the video in about 800 by 600 points; a video of unknown size gets 16:9.
    private var size: CGSize {
        let aspect = video.aspect ?? 16 / 9
        return aspect >= 4 / 3 ? CGSize(width: 800, height: 800 / aspect) : CGSize(width: 600 * aspect, height: 600)
    }
}

/// AppKit's player, with the controls and full screen the system's own players have. SwiftUI's
/// `VideoPlayer` alone leaves AVKit unlinked, and the app then stops the first time one is shown
/// ("failed to demangle superclass of VideoPlayerView").
private struct PlayerView: NSViewRepresentable {
    let player: AVPlayer

    func makeNSView(context: Context) -> AVPlayerView {
        let view = AVPlayerView()
        view.player = player
        view.controlsStyle = .floating
        view.allowsPictureInPicturePlayback = true
        return view
    }

    func updateNSView(_ view: AVPlayerView, context: Context) {
        view.player = player
    }
}

/// An image or a video whose file is not here: its preview or poster, large, with the one action
/// that gets the file.
struct MediaPreviewSheet: View {
    let message: Message
    let store: SelfEchoStore
    @State private var error: String?
    @Environment(\.dismiss) private var dismiss
    @Environment(\.cardHandlers) private var handlers

    var body: some View {
        if case .file(let file) = message.content {
            VStack(alignment: .leading, spacing: 12) {
                Text("\(file.name) from \(message.fromName), \(Format.time(message.atMs))")
                    .font(.headline)
                if let image = PreviewImages.image(for: file) {
                    Image(platformImage: image)
                        .resizable()
                        .scaledToFit()
                        .clipShape(RoundedRectangle(cornerRadius: SelfEchoMetrics.tileRadius, style: .continuous))
                        .overlay(alignment: .bottomTrailing) {
                            if let video = file.video {
                                Label(Format.clock(ms: video.durationMs), systemImage: "play.fill")
                                    .font(.callout.monospacedDigit().weight(.semibold))
                                    .foregroundStyle(.white)
                                    .padding(.horizontal, 9)
                                    .padding(.vertical, 4)
                                    .background(.black.opacity(0.55), in: .capsule)
                                    .padding(10)
                            }
                        }
                        .frame(minWidth: 480, maxWidth: 820, minHeight: 300, maxHeight: 620)
                        .accessibilityLabel(file.video == nil ? "Preview of \(file.name)" : "Poster of \(file.name)")
                }
                if let text = file.image?.text, !text.isEmpty {
                    Text(text)
                        .textSelection(.enabled)
                }
                Text(FileWording.status(file, progress: store.progress[file.hash], holderNames: file.holders.compactMap(store.deviceName)))
                    .foregroundStyle(.secondary)
                if let error {
                    Text(error).foregroundStyle(.red)
                }
                GlassEffectContainer(spacing: 10) {
                    HStack {
                        if let markdown = file.image?.markdown, !markdown.isEmpty {
                            Button("Copy Markdown") { handlers.copy(markdown) }
                                .buttonStyle(.glass)
                                .buttonBorderShape(.capsule)
                        }
                        if let text = file.image?.text, !text.isEmpty {
                            Button("Copy text") { handlers.copy(text) }
                                .buttonStyle(.glass)
                                .buttonBorderShape(.capsule)
                        }
                        Spacer()
                        Button("Close") { dismiss() }
                            .buttonStyle(.glass)
                            .buttonBorderShape(.capsule)
                            .keyboardShortcut(.cancelAction)
                        let action = FileAction(file.here)
                        if action == .get || action == .putBack {
                            Button(action.title) {
                                do {
                                    try action == .get ? store.getFile(file.hash) : store.putBack(file.hash)
                                    dismiss()
                                } catch {
                                    self.error = userMessage(for: error)
                                }
                            }
                            .buttonStyle(.glassProminent)
                            .buttonBorderShape(.capsule)
                            .keyboardShortcut(.defaultAction)
                        }
                    }
                }
            }
            .padding(20)
        }
    }
}

/// Inspects an image's recognized Markdown and plain text alongside its picture.
struct ImageInspectorSheet: View {
    let messageID: String
    let store: SelfEchoStore
    let actions: MacActions
    @State private var mode: Mode = .markdown
    @State private var recognizing = false
    @Environment(\.dismiss) private var dismiss

    enum Mode: String, CaseIterable {
        case markdown = "Markdown"
        case plain = "Plain text"
    }

    private var message: Message? {
        store.timeline.messages.first { $0.id == messageID }
    }

    var body: some View {
        if let message, case .file(let file) = message.content, let info = file.image {
            let markdown = info.markdown?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            let plain = info.text?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            let activeText = mode == .markdown && !markdown.isEmpty ? markdown : (plain.isEmpty ? markdown : plain)

            VStack(alignment: .leading, spacing: 14) {
                HStack {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(file.name)
                            .font(.headline)
                            .lineLimit(1)
                            .truncationMode(.middle)
                        Text("\(message.fromName), \(Format.time(message.atMs)) · \(info.width)×\(info.height)")
                            .font(.callout)
                            .foregroundStyle(.secondary)
                    }
                    Spacer()
                    if case .yes = file.here {
                        Button(recognizing ? "Recognizing…" : "Recognize again") {
                            recognizing = true
                            actions.recognizeText(message)
                            Task {
                                try? await Task.sleep(for: .milliseconds(600))
                                recognizing = false
                            }
                        }
                        .buttonStyle(.bordered)
                        .buttonBorderShape(.capsule)
                        .disabled(recognizing)
                    }
                }

                HStack(alignment: .top, spacing: 16) {
                    if let image = localImage(for: file) ?? PreviewImages.image(for: file) {
                        Image(platformImage: image)
                            .resizable()
                            .scaledToFit()
                            .clipShape(RoundedRectangle(cornerRadius: SelfEchoMetrics.tileRadius, style: .continuous))
                            .frame(maxWidth: 340, maxHeight: 380)
                    }

                    VStack(alignment: .leading, spacing: 10) {
                        HStack {
                            Text("Text in the image")
                                .font(.subheadline.weight(.semibold))
                            Spacer()
                            if !markdown.isEmpty && !plain.isEmpty {
                                Picker("", selection: $mode) {
                                    ForEach(Mode.allCases, id: \.self) { item in
                                        Text(item.rawValue).tag(item)
                                    }
                                }
                                .pickerStyle(.segmented)
                                .labelsHidden()
                                .frame(width: 170)
                            }
                        }

                        ScrollView {
                            Text(activeText.isEmpty ? "No text recognized yet." : activeText)
                                .font(.system(.callout, design: .monospaced))
                                .textSelection(.enabled)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                        .padding(10)
                        .frame(minWidth: 320, maxHeight: 340)
                        .background(.background.secondary, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                    }
                }

                HStack(spacing: 10) {
                    if !markdown.isEmpty {
                        Button("Copy Markdown") { actions.copy(markdown) }
                            .buttonStyle(.borderedProminent)
                            .buttonBorderShape(.capsule)
                    }
                    if !plain.isEmpty {
                        Button("Copy text") { actions.copy(plain) }
                            .buttonStyle(.bordered)
                            .buttonBorderShape(.capsule)
                    }
                    if !activeText.isEmpty {
                        Button("Send as text") {
                            actions.sendText(activeText, to: store.timeline.conversation)
                            dismiss()
                        }
                        .buttonStyle(.bordered)
                        .buttonBorderShape(.capsule)
                    }
                    Spacer()
                    Button("Done") { dismiss() }
                        .buttonStyle(.glass)
                        .buttonBorderShape(.capsule)
                        .keyboardShortcut(.cancelAction)
                }
            }
            .padding(20)
            .frame(minWidth: 720, minHeight: 460)
            .onAppear {
                if markdown.isEmpty && !plain.isEmpty { mode = .plain }
            }
        } else {
            VStack(spacing: 12) {
                Text("That image is no longer here.")
                    .foregroundStyle(.secondary)
                Button("Done") { dismiss() }
            }
            .padding(24)
        }
    }

    private func localImage(for file: FileCard) -> NSImage? {
        guard case .yes(let path) = file.here else { return nil }
        return NSImage(contentsOfFile: path)
    }
}
