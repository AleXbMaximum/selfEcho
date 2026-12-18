import SelfEchoCore
import SwiftUI

/// One message, drawn for its content, with Keep on hover and in its context menu. It can be
/// dragged onto a conversation, and chosen with others where the list offers `messageChoosing`.
public struct MessageView: View {
    let message: Message
    let store: SelfEchoStore
    @State private var hovering = false
    @State private var error: String?
    /// The messages a Recall asked about, until the user answers.
    @State private var recalling: [String]?
    @Environment(\.cardHandlers) private var handlers
    @Environment(\.messageChoosing) private var choosing

    public init(message: Message, store: SelfEchoStore) {
        self.message = message
        self.store = store
    }

    public var body: some View {
        let chosen = choosing?.isChosen(message.id) ?? false
        VStack(alignment: message.isMine ? .trailing : .leading, spacing: 4) {
            draggableContent
                .overlay {
                    if chosen {
                        RoundedRectangle(cornerRadius: SelfEchoMetrics.bubbleRadius + 3, style: .continuous)
                            .strokeBorder(Color.accentColor, lineWidth: 2)
                            .padding(-3)
                            .allowsHitTesting(false)
                    }
                }
                .contentShape(.rect(cornerRadius: SelfEchoMetrics.bubbleRadius))
                .onTapGesture(perform: click)
                .accessibilityAddTraits(chosen ? .isSelected : [])
                .overlay(alignment: message.isMine ? .topLeading : .topTrailing) {
                    HStack(spacing: 4) {
                        keepButton
                        if hovering, case .text = message.content {
                            Image(systemName: "arrowshape.turn.up.right")
                                .frame(width: 26, height: 26)
                                .contentShape(.rect)
                                .help("Drag to a conversation to forward")
                                .draggable(MessageTransfer(ids: carried)) {
                                    MessageDragPreview(message: message, count: carried.count)
                                }
                        }
                        if hovering, let copy = AttachmentCopy.preferred(for: [message]) {
                            Button { handlers.copyAttachment(copy) } label: {
                                Image(systemName: "doc.on.doc")
                                    .font(.caption.weight(.medium))
                                    .frame(width: 26, height: 26)
                                    .contentShape(.circle)
                            }
                            .buttonStyle(.plain)
                            .glassEffect(.regular.interactive(), in: .circle)
                            .help(copy.title)
                            .accessibilityLabel(copy.title)
                            #if os(macOS)
                            if case .file(let file) = message.content, case .yes(let path) = file.here {
                                FileDragHandle(url: URL(filePath: path), report: store.report)
                                    .frame(width: 26, height: 26)
                                    .help("Drag the file to Finder or another app")
                            }
                            #endif
                        }
                    }
                    .fixedSize()
                    .alignmentGuide(.leading) { $0.width + 6 }
                    .alignmentGuide(.trailing) { _ in -6 }
                }
                .padding(message.isMine ? .leading : .trailing, 94)
            if store.recognizing.contains(message.id) {
                Text("Recognizing text…").font(.callout)
            }
            if let failure = store.recognitionErrors[message.id] {
                Text(failure).font(.callout).textSelection(.enabled)
            }
            if let error {
                Text(error)
                    .font(.caption)
                    .foregroundStyle(.red)
            }
        }
        .frame(maxWidth: .infinity, alignment: message.isMine ? .trailing : .leading)
        .onHover { over in
            withAnimation(.snappy(duration: 0.18)) { hovering = over }
        }
        .contextMenu { menu }
        .confirmationDialog(
            recallQuestion,
            isPresented: Binding(get: { recalling != nil }, set: { if !$0 { recalling = nil } }),
            titleVisibility: .visible,
            presenting: recalling
        ) { ids in
            Button("Recall", role: .destructive) {
                Task {
                    do { try await store.recall(ids) }
                    catch { store.report(userMessage(for: error)) }
                }
            }
        } message: { ids in
            Text(Format.recallConsequence(count: ids.count))
        }
    }

    private var recallQuestion: String {
        guard let recalling else { return "" }
        return "Recall \(Format.messageCount(recalling.count)) from every device?"
    }

    @ViewBuilder
    private var draggableContent: some View {
        if case .text = message.content {
            content
        } else {
            content.draggable(MessageTransfer(ids: carried)) {
                MessageDragPreview(message: message, count: carried.count)
            }
        }
    }

    @ViewBuilder
    private var content: some View {
        switch message.content {
        case .text(let text):
            TextBubble(text: text, isMine: message.isMine)
        case .file(let file):
            if file.image != nil {
                ImageCard(message: message, file: file, store: store, error: $error)
            } else if file.video != nil {
                VideoCard(message: message, file: file, store: store, error: $error)
            } else {
                FileCardView(file: file, store: store, error: $error)
            }
        }
    }

    /// What a drag or Send to of this message takes.
    private var carried: [String] {
        choosing?.carried(message) ?? [message.id]
    }

    /// An image opens large and a video plays, also one sent without a poster.
    private var opens: Bool {
        guard case .file(let file) = message.content else { return false }
        return file.image != nil || file.kind == .video
    }

    private func click() {
        if choosing?.click(message) == true { return }
        if opens { handlers.open(message) }
    }

    @ViewBuilder
    private var keepButton: some View {
        if hovering || message.kept {
            Button {
                attempt($error) { try store.setKept(message, !message.kept) }
            } label: {
                Image(systemName: message.kept ? "pin.fill" : "pin")
                    .font(.caption.weight(.medium))
                    .foregroundStyle(message.kept ? Color.accentColor : .secondary)
                    .frame(width: 26, height: 26)
                    .contentShape(.circle)
            }
            .buttonStyle(.plain)
            .glassEffect(
                message.kept ? .regular.tint(.accentColor.opacity(0.18)).interactive() : .regular.interactive(),
                in: .circle
            )
            .help(message.kept ? "Kept on every device. Click to stop keeping." : "Keep on every device")
            .accessibilityLabel(message.kept ? "Don't keep" : "Keep")
            .transition(.scale(scale: 0.85).combined(with: .opacity))
        }
    }

    @ViewBuilder
    private var menu: some View {
        let ids = carried
        switch message.content {
        case .text(let text):
            Button("Copy") { handlers.copy(text) }
        case .file(let file):
            let copy = AttachmentCopy.preferred(for: [message])
            if ids.count > 1, let selectionCopy {
                Button(selectionCopy.title) { handlers.copyAttachment(selectionCopy) }
            } else if copy != nil {
                if file.kind == .image {
                    Button("Copy image") { handlers.copyAttachment(.image(message.id)) }
                }
                Button("Copy file") { handlers.copyAttachment(.files([message.id])) }
            }
            if copy != nil {
                Button("Save As…") { handlers.saveAs(message.id) }
                if !opens { Button("Open") { handlers.open(message) } }
            }
            if opens {
                Button(file.kind == .video ? "Play" : "Open") { handlers.open(message) }
            }
            let action = FileAction(file.here)
            Button(action.title) {
                perform(action, hash: file.hash, store: store, handlers: handlers, error: $error)
            }
            let recognized = file.image?.recognized
            if let markdown = recognized?.markdown {
                Button("Copy Markdown") { handlers.copy(markdown) }
            }
            if let text = recognized?.text {
                Button("Copy text") { handlers.copy(text) }
            }
            if file.image != nil, recognized?.isEmpty == false || copy != nil {
                Button("Inspect text & Markdown") { handlers.inspectOcr(message) }
            }
            if file.image != nil, case .yes = file.here {
                Button(store.recognizing.contains(message.id) ? "Recognizing…" : "Recognize text") {
                    handlers.recognizeText(message)
                }
                .disabled(store.recognizing.contains(message.id))
            }
        }
        Divider()
        Menu(ids.count > 1 ? "Send \(Format.messageCount(ids.count)) to" : "Send to") {
            ForEach(store.sendTargets, id: \.self) { target in
                Button(Format.sendTarget(store.device(of: target)?.name)) {
                    handlers.forward(ids, target)
                }
            }
        }
        .disabled(store.sendTargets.isEmpty)
        Button(message.kept ? "Don't keep" : "Keep") {
            attempt($error) { try store.setKept(message, !message.kept) }
        }
        Divider()
        Button(ids.count > 1 ? "Recall \(Format.messageCount(ids.count))…" : "Recall…", role: .destructive) {
            recalling = ids
        }
    }

    private var selectionCopy: AttachmentCopy? {
        guard let choosing else { return nil }
        return AttachmentCopy.preferred(for: store.timeline.messages.filter { choosing.isChosen($0.id) })
    }
}

/// What follows the pointer while messages are dragged.
struct MessageDragPreview: View {
    let message: Message
    let count: Int

    var body: some View {
        Label(title, systemImage: count > 1 ? "square.stack" : symbol)
            .lineLimit(1)
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .frame(maxWidth: 260)
            .background(.regularMaterial, in: .capsule)
    }

    private var title: String {
        if count > 1 { return Format.messageCount(count) }
        switch message.content {
        case .text(let text): return text
        case .file(let file): return file.name
        }
    }

    private var symbol: String {
        guard case .file(let file) = message.content else { return "text.bubble" }
        switch file.kind {
        case .image: return "photo"
        case .video: return "film"
        case .pdf, .other: return "doc"
        }
    }
}

/// Runs a file card's action, keeping its error for the card.
@MainActor
public func perform(_ action: FileAction, hash: String, store: SelfEchoStore, handlers: CardHandlers, error: Binding<String?>) {
    switch action {
    case .show(let path): handlers.reveal(path)
    case .get: attempt(error) { try store.getFile(hash) }
    case .stop: attempt(error) { try store.stopFile(hash) }
    case .putBack: attempt(error) { try store.putBack(hash) }
    }
}

struct TextBubble: View {
    let text: String
    let isMine: Bool

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: SelfEchoMetrics.bubbleRadius, style: .continuous)
        Text(text)
            .textSelection(.enabled)
            .padding(.horizontal, 14)
            .padding(.vertical, 9)
            .background(
                isMine ? AnyShapeStyle(Color.accentColor.opacity(0.18)) : AnyShapeStyle(.fill.tertiary),
                in: shape
            )
            .overlay(
                shape.strokeBorder(
                    isMine ? Color.accentColor.opacity(0.14) : Color.primary.opacity(0.06),
                    lineWidth: 0.5
                )
            )
            .frame(maxWidth: 520, alignment: isMine ? .trailing : .leading)
    }
}

public struct FileCardView: View {
    let file: FileCard
    let store: SelfEchoStore
    @Binding var error: String?
    @Environment(\.cardHandlers) private var handlers

    public var body: some View {
        let action = FileAction(file.here)
        let shape = RoundedRectangle(cornerRadius: SelfEchoMetrics.cardRadius, style: .continuous)
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 12) {
                FileTypeIcon(file: file)
                VStack(alignment: .leading, spacing: 2) {
                    Text(file.name)
                        .fontWeight(.semibold)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    Text(status)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                }
                Spacer(minLength: 8)
                actionButton(action)
            }
            if case .arriving(let done) = file.here {
                ProgressView(value: store.progress[file.hash]?.fraction ?? fraction(done))
                    .accessibilityLabel("Arriving")
            }
        }
        .padding(12)
        .frame(maxWidth: 380, alignment: .leading)
        .background(.background.secondary, in: shape)
        .overlay(shape.strokeBorder(.primary.opacity(0.08), lineWidth: 0.5))
    }

    private var status: String {
        FileWording.status(file, progress: store.progress[file.hash], holderNames: file.holders.compactMap(store.deviceName))
    }

    private func fraction(_ done: UInt64) -> Double {
        file.size == 0 ? 0 : Double(done) / Double(file.size)
    }

    @ViewBuilder
    private func actionButton(_ action: FileAction) -> some View {
        let run = { perform(action, hash: file.hash, store: store, handlers: handlers, error: $error) }
        if action == .stop {
            Button(action: run) {
                Image(systemName: "xmark")
                    .font(.caption.weight(.semibold))
            }
            .buttonStyle(.bordered)
            .buttonBorderShape(.circle)
            .controlSize(.small)
            .help("Stop receiving")
            .accessibilityLabel("Stop receiving \(file.name)")
        } else {
            Button(action.shortTitle, action: run)
                .buttonStyle(.bordered)
                .buttonBorderShape(.capsule)
                .controlSize(.small)
                .accessibilityLabel("\(action.title): \(file.name)")
        }
    }
}

public struct ImageCard: View {
    let message: Message
    let file: FileCard
    let store: SelfEchoStore
    @Binding var error: String?
    @Environment(\.cardHandlers) private var handlers

    public var body: some View {
        let shape = RoundedRectangle(cornerRadius: SelfEchoMetrics.cardRadius, style: .continuous)
        VStack(alignment: .leading, spacing: 0) {
            preview
                .accessibilityElement()
                .accessibilityLabel("Image \(file.name)")
                .accessibilityAddTraits(.isButton)
                .accessibilityHint("Opens it large")
                .accessibilityAction { handlers.open(message) }
            if let recognized = file.image?.recognized, let summary = recognized.summary {
                Divider()
                VStack(alignment: .leading, spacing: 8) {
                    HStack(alignment: .top, spacing: 8) {
                        Image(systemName: "textformat")
                            .foregroundStyle(.secondary)
                            .accessibilityHidden(true)
                        Text(summary.replacingOccurrences(of: "\n", with: " / "))
                            .font(.callout)
                            .lineLimit(2)
                            .textSelection(.enabled)
                    }
                    HStack(spacing: 8) {
                        if let markdown = recognized.markdown {
                            Button("Copy Markdown") { handlers.copy(markdown) }
                                .buttonStyle(.borderedProminent)
                                .buttonBorderShape(.capsule)
                                .controlSize(.small)
                        }
                        if let text = recognized.text {
                            Button("Copy text") { handlers.copy(text) }
                                .buttonStyle(.bordered)
                                .buttonBorderShape(.capsule)
                                .controlSize(.small)
                        }
                        Spacer(minLength: 4)
                        Button("Inspect") { handlers.inspectOcr(message) }
                            .buttonStyle(.borderless)
                            .font(.callout)
                    }
                }
                .padding(12)
            }
            if case .yes = file.here {} else {
                Divider()
                FileStatusRow(file: file, store: store, error: $error)
            }
        }
        .frame(maxWidth: 380, alignment: .leading)
        .background(.background.secondary, in: shape)
        .clipShape(shape)
        .overlay(shape.strokeBorder(.primary.opacity(0.08), lineWidth: 0.5))
    }

    @ViewBuilder
    private var preview: some View {
        if let image = PreviewImages.image(for: file), let info = file.image {
            Image(platformImage: image)
                .resizable()
                .aspectRatio(CGFloat(max(info.width, 1)) / CGFloat(max(info.height, 1)), contentMode: .fit)
                .frame(maxWidth: 380, maxHeight: 300)
        } else {
            Label(file.name, systemImage: "photo")
                .frame(maxWidth: .infinity, minHeight: 120)
                .foregroundStyle(.secondary)
        }
    }
}

/// Where a picture's file is, with the one action for it, under an image or a video.
struct FileStatusRow: View {
    let file: FileCard
    let store: SelfEchoStore
    @Binding var error: String?
    @Environment(\.cardHandlers) private var handlers

    var body: some View {
        HStack(spacing: 10) {
            Text(FileWording.status(file, progress: store.progress[file.hash], holderNames: file.holders.compactMap(store.deviceName)))
                .font(.callout)
                .foregroundStyle(.secondary)
            Spacer(minLength: 8)
            let action = FileAction(file.here)
            Button(action.shortTitle) {
                perform(action, hash: file.hash, store: store, handlers: handlers, error: $error)
            }
            .buttonStyle(.bordered)
            .buttonBorderShape(.capsule)
            .controlSize(.small)
        }
        .padding(12)
    }
}

/// A video: its poster with a play mark and its length. Clicking the message plays it.
public struct VideoCard: View {
    let message: Message
    let file: FileCard
    let store: SelfEchoStore
    @Binding var error: String?
    @Environment(\.cardHandlers) private var handlers

    public var body: some View {
        let shape = RoundedRectangle(cornerRadius: SelfEchoMetrics.cardRadius, style: .continuous)
        VStack(alignment: .leading, spacing: 0) {
            poster
                .overlay {
                    Image(systemName: "play.fill")
                        .font(.title2)
                        .foregroundStyle(.white)
                        .frame(width: 52, height: 52)
                        .glassEffect(.regular.tint(.black.opacity(0.25)), in: .circle)
                }
                .overlay(alignment: .bottomTrailing) {
                    if let video = file.video {
                        Text(Format.clock(ms: video.durationMs))
                            .font(.caption.monospacedDigit().weight(.semibold))
                            .foregroundStyle(.white)
                            .padding(.horizontal, 7)
                            .padding(.vertical, 3)
                            .background(.black.opacity(0.55), in: .capsule)
                            .padding(8)
                    }
                }
                .accessibilityElement()
                .accessibilityLabel("Video \(file.name), \(file.video.map { Format.clock(ms: $0.durationMs) } ?? "")")
                .accessibilityAddTraits(.isButton)
                .accessibilityHint("Plays it")
                .accessibilityAction { handlers.open(message) }
            if case .yes = file.here {} else {
                Divider()
                FileStatusRow(file: file, store: store, error: $error)
            }
        }
        .frame(maxWidth: 380, alignment: .leading)
        .background(.background.secondary, in: shape)
        .clipShape(shape)
        .overlay(shape.strokeBorder(.primary.opacity(0.08), lineWidth: 0.5))
    }

    @ViewBuilder
    private var poster: some View {
        if let image = PreviewImages.image(for: file), let info = file.video {
            Image(platformImage: image)
                .resizable()
                .aspectRatio(CGFloat(max(info.width, 1)) / CGFloat(max(info.height, 1)), contentMode: .fit)
                .frame(maxWidth: 380, maxHeight: 300)
        } else {
            Label(file.name, systemImage: "film")
                .frame(maxWidth: .infinity, minHeight: 120)
                .foregroundStyle(.secondary)
        }
    }
}
