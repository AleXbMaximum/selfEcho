import AVKit
import ImageIO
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
                let recognized = file.image?.recognized
                if let text = recognized?.text {
                    Text(text)
                        .textSelection(.enabled)
                }
                Text(FileWording.status(file, progress: store.progress[file.hash], holderNames: file.holders.compactMap(store.deviceName)))
                    .foregroundStyle(EchoInk.detail)
                if let error {
                    Text(error).foregroundStyle(.red)
                }
                GlassEffectContainer(spacing: 10) {
                    HStack {
                        if let markdown = recognized?.markdown {
                            Button("Copy Markdown") { handlers.copy(markdown) }
                                .buttonStyle(.glass)
                                .buttonBorderShape(.capsule)
                        }
                        if let text = recognized?.text {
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
    /// The message as it was when the sheet opened, from the timeline or from search results.
    let opened: Message
    let store: SelfEchoStore
    let actions: MacActions
    @State private var mode: Mode = .markdown
    /// The image file, read once for the path it is at.
    @State private var picture: CGImage?
    /// The message as the core holds it after text was found, when the timeline does not show it.
    @State private var refreshed: Message?
    @State private var error: String?
    @Environment(\.dismiss) private var dismiss

    enum Mode: String, CaseIterable {
        case markdown = "Markdown"
        case plain = "Plain text"
    }

    /// The timeline's copy carries text found after the sheet opened.
    private var message: Message {
        store.timeline.messages.first { $0.id == opened.id } ?? refreshed ?? opened
    }

    private var localPath: String? {
        guard case .file(let file) = message.content, case .yes(let path) = file.here else { return nil }
        return path
    }

    var body: some View {
        let message = message
        if case .file(let file) = message.content, let info = file.image {
            let recognized = info.recognized
            let shown = recognized.shown(preferringMarkdown: mode == .markdown)
            let recognizing = actions.isRecognizing(message.id)

            VStack(alignment: .leading, spacing: 14) {
                HStack {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(file.name)
                            .font(.headline)
                            .lineLimit(1)
                            .truncationMode(.middle)
                        Text("\(message.fromName), \(Format.time(message.atMs)) · \(info.width)×\(info.height)")
                            .font(.callout)
                            .foregroundStyle(EchoInk.detail)
                    }
                    Spacer()
                    if case .yes = file.here {
                        Button("Copy image") { actions.copyAttachment(.image(message.id)) }
                            .buttonStyle(.bordered)
                            .buttonBorderShape(.capsule)
                        Button(recognizing ? "Recognizing…" : (recognized.isEmpty ? "Recognize text" : "Recognize again")) {
                            actions.recognizeText(message)
                        }
                        .buttonStyle(.bordered)
                        .buttonBorderShape(.capsule)
                        .disabled(recognizing)
                    }
                }

                HStack(alignment: .top, spacing: 16) {
                    Group {
                        if let picture {
                            Image(decorative: picture, scale: 1)
                                .resizable()
                        } else if let preview = PreviewImages.image(for: file) {
                            Image(platformImage: preview)
                                .resizable()
                        }
                    }
                    .scaledToFit()
                    .clipShape(RoundedRectangle(cornerRadius: SelfEchoMetrics.tileRadius, style: .continuous))
                    .frame(maxWidth: 340, maxHeight: 380)
                    .contextMenu {
                        if case .yes = file.here {
                            Button("Copy image") { actions.copyAttachment(.image(message.id)) }
                            Button("Copy file") { actions.copyAttachment(.files([message.id])) }
                        }
                    }

                    VStack(alignment: .leading, spacing: 10) {
                        if let failure = store.recognitionErrors[message.id] {
                            Text(failure).font(.callout).textSelection(.enabled)
                        }
                        HStack {
                            Text("Text in the image")
                                .font(.subheadline.weight(.semibold))
                            Spacer()
                            if recognized.markdown != nil && recognized.text != nil {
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
                            Text(shown ?? "No text recognized yet.")
                                .font(.system(.callout, design: .monospaced))
                                .textSelection(.enabled)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                        .padding(10)
                        .frame(minWidth: 320, maxHeight: 340)
                        .background(EchoInk.raised, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                    }
                }

                if let error {
                    Text(error).foregroundStyle(.red)
                }

                HStack(spacing: 10) {
                    if let markdown = recognized.markdown {
                        Button("Copy Markdown") { actions.copy(markdown) }
                            .buttonStyle(.borderedProminent)
                            .buttonBorderShape(.capsule)
                    }
                    if let text = recognized.text {
                        Button("Copy text") { actions.copy(text) }
                            .buttonStyle(.bordered)
                            .buttonBorderShape(.capsule)
                    }
                    if let shown {
                        Button("Send as text to \(Format.recipient(store.device(of: store.timeline.conversation)?.name))") {
                            actions.sendText(shown, to: store.timeline.conversation)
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
                if recognized.markdown == nil && recognized.text != nil { mode = .plain }
            }
            .task(id: localPath) {
                picture = nil
                guard let localPath else { return }
                picture = await Self.picture(at: localPath)
            }
            .onChange(of: recognizing) { _, running in
                guard !running, !store.timeline.messages.contains(where: { $0.id == opened.id }) else { return }
                Task {
                    do {
                        refreshed = try await store.message(opened.id)
                        error = nil
                    } catch {
                        self.error = userMessage(for: error)
                    }
                }
            }
        } else {
            VStack(spacing: 12) {
                Text("That image is no longer here.")
                    .foregroundStyle(EchoInk.detail)
                Button("Done") { dismiss() }
            }
            .padding(24)
        }
    }

    /// The file at about twice the size the sheet shows it, upright. `nil` when it cannot be read,
    /// and the sheet then shows the preview that came with the message.
    @concurrent
    private static func picture(at path: String) async -> CGImage? {
        guard let source = CGImageSourceCreateWithURL(URL(filePath: path) as CFURL, nil) else { return nil }
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceThumbnailMaxPixelSize: 1024,
        ]
        return CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary)
    }
}
