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
                if let text = file.image?.text {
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
                        if let text = file.image?.text {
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
