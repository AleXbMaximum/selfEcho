import SelfEchoCore
import SelfEchoKit
import SwiftUI

/// Every image, newest first.
struct ImagesView: View {
    let store: SelfEchoStore
    @Environment(\.cardHandlers) private var handlers

    var body: some View {
        let timeline = store.images
        ScrollView {
            if timeline.isLoaded && timeline.messages.isEmpty {
                ContentUnavailableView("No images yet", systemImage: "photo",
                                       description: Text("Images sent from any device show up here."))
                    .padding(.top, 80)
            }
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 150, maximum: 240), spacing: 12)], spacing: 12) {
                ForEach(timeline.messages.reversed(), id: \.id) { message in
                    ImageTile(message: message, store: store)
                }
                if timeline.hasOlder {
                    ProgressView()
                        .controlSize(.small)
                        .onAppear { Task { await store.loadOlder(timeline) } }
                }
            }
            .padding(20)
            if let error = timeline.loadError {
                ErrorLine(text: error, placement: .inline) { timeline.loadError = nil }
                    .padding(.horizontal, 20)
            }
        }
        .scrollEdgeEffectStyle(.soft, for: .all)
        .task {
            if !timeline.isLoaded { await store.loadNewest(timeline) }
        }
    }
}

struct ImageTile: View {
    let message: Message
    let store: SelfEchoStore
    @State private var error: String?
    @Environment(\.cardHandlers) private var handlers

    var body: some View {
        if case .file(let file) = message.content {
            let shape = RoundedRectangle(cornerRadius: SelfEchoMetrics.tileRadius, style: .continuous)
            VStack(alignment: .leading, spacing: 5) {
                Button {
                    handlers.openImage(message)
                } label: {
                    Color.clear
                        .aspectRatio(4 / 3, contentMode: .fit)
                        .overlay {
                            if let image = PreviewImages.image(for: file) {
                                Image(platformImage: image)
                                    .resizable()
                                    .scaledToFill()
                            } else {
                                Image(systemName: "photo")
                                    .foregroundStyle(.secondary)
                            }
                        }
                        .clipShape(shape)
                        .overlay(shape.strokeBorder(.primary.opacity(0.08), lineWidth: 0.5))
                        .overlay(alignment: .topTrailing) {
                            if message.kept {
                                GlassPinBadge()
                                    .padding(6)
                            }
                        }
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Image \(file.name) from \(message.fromName)")
                Text("\(message.fromName), \(Format.moment(message.atMs))")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                if let error {
                    Text(error).font(.caption).foregroundStyle(.red)
                }
            }
            .contextMenu {
                let action = FileAction(file.here)
                Button(action.title) { perform(action, hash: file.hash, store: store, handlers: handlers, error: $error) }
                if let text = file.image?.text {
                    Button("Copy text") { handlers.copy(text) }
                }
                Divider()
                Button(message.kept ? "Don't keep" : "Keep") {
                    attempt($error) { try store.setKept(message, !message.kept) }
                }
            }
        }
    }


}

/// Every file that is not an image, newest first, with Keep and the one action for each.
struct FilesView: View {
    let store: SelfEchoStore

    var body: some View {
        let timeline = store.files
        List {
            ForEach(timeline.messages.reversed(), id: \.id) { message in
                FileRow(message: message, store: store)
            }
            if timeline.hasOlder {
                ProgressView()
                    .controlSize(.small)
                    .frame(maxWidth: .infinity)
                    .onAppear { Task { await store.loadOlder(timeline) } }
            }
            if let error = timeline.loadError {
                ErrorLine(text: error, placement: .inline) { timeline.loadError = nil }
            }
        }
        .listStyle(.inset)
        .scrollEdgeEffectStyle(.soft, for: .all)
        .overlay {
            if timeline.isLoaded && timeline.messages.isEmpty {
                ContentUnavailableView("No files yet", systemImage: "doc",
                                       description: Text("Files sent from any device show up here."))
            }
        }
        .task {
            if !timeline.isLoaded { await store.loadNewest(timeline) }
        }
    }
}

struct FileRow: View {
    let message: Message
    let store: SelfEchoStore
    @State private var error: String?
    @Environment(\.cardHandlers) private var handlers

    var body: some View {
        if case .file(let file) = message.content {
            let action = FileAction(file.here)
            HStack(spacing: 12) {
                Image(systemName: "doc")
                    .font(.title3)
                    .foregroundStyle(.secondary)
                    .frame(width: 32, height: 32)
                    .background(.fill.tertiary, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text(file.name)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    Text(FileWording.listing(
                        file, from: sender, kept: message.kept, holderNames: file.holders.compactMap(store.deviceName)
                    ))
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    if case .arriving(let done) = file.here {
                        ProgressView(value: store.progress[file.hash]?.fraction ?? Double(done) / Double(max(file.size, 1)))
                            .frame(maxWidth: 320)
                    }
                    if let error {
                        Text(error).font(.caption).foregroundStyle(.red)
                    }
                }
                Spacer(minLength: 12)
                Toggle(isOn: Binding(get: { message.kept }, set: { kept in attempt($error) { try store.setKept(message, kept) } })) {
                    Image(systemName: message.kept ? "pin.fill" : "pin")
                }
                .toggleStyle(.button)
                .buttonStyle(.borderless)
                .help(message.kept ? "Kept on every device" : "Keep on every device")
                .accessibilityLabel("Keep")
                Button(action.shortTitle) { perform(action, hash: file.hash, store: store, handlers: handlers, error: $error) }
                    .buttonStyle(.bordered)
                    .buttonBorderShape(.capsule)
                    .frame(minWidth: 64)
                    .accessibilityLabel("\(action.title): \(file.name)")
            }
            .padding(.vertical, 6)
            .contextMenu {
                Button(action.title) { perform(action, hash: file.hash, store: store, handlers: handlers, error: $error) }
                Button(message.kept ? "Don't keep" : "Keep") {
                    attempt($error) { try store.setKept(message, !message.kept) }
                }
            }
        }
    }

    private var sender: String {
        if message.isMine, let this = store.thisDevice { return "this \(Format.platformName(this.platform))" }
        return message.fromName
    }


}

/// Messages, file names and text in images that contain every word, newest first.
struct SearchResultsView: View {
    let store: SelfEchoStore
    let words: String
    @State private var results: [Message] = []
    @State private var searched = false
    @State private var error: String?

    var body: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 16) {
                if let error {
                    ErrorLine(text: error, placement: .inline) { self.error = nil }
                } else if searched && results.isEmpty {
                    ContentUnavailableView.search(text: words)
                }
                ForEach(results, id: \.id) { message in
                    VStack(alignment: message.isMine ? .trailing : .leading, spacing: 4) {
                        Text("\(message.fromName), \(Format.day(message.atMs)) \(Format.time(message.atMs))")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                        MessageView(message: message, store: store)
                    }
                    .frame(maxWidth: .infinity, alignment: message.isMine ? .trailing : .leading)
                }
            }
            .padding(20)
        }
        .scrollEdgeEffectStyle(.soft, for: .all)
        .task(id: words) {
            // Waits for a pause in typing before asking the core.
            try? await Task.sleep(for: .milliseconds(200))
            guard !Task.isCancelled else { return }
            do {
                results = try await store.search(words)
                error = nil
            } catch {
                self.error = userMessage(for: error)
            }
            searched = true
        }
    }
}

/// An image whose file is not here: its preview, large, with the one action that gets it.
struct ImagePreviewSheet: View {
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
                        .frame(minWidth: 480, maxWidth: 820, minHeight: 300, maxHeight: 620)
                        .accessibilityLabel("Preview of \(file.name)")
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
