import SelfEchoCore
import SelfEchoKit
import SwiftUI

/// Messages, file names and text in images that contain every word, newest first.
struct SearchResultsView: View {
    let store: SelfEchoStore
    let words: String
    @State private var results: [Message] = []
    @State private var searched = false
    @State private var error: String?
    private struct Query: Equatable {
        let words: String
        let revision: UInt64
    }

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
                        Text(heading(message))
                            .font(.caption)
                            .foregroundStyle(EchoInk.detail)
                        MessageView(message: message, store: store)
                    }
                    .frame(maxWidth: .infinity, alignment: message.isMine ? .trailing : .leading)
                }
            }
            .padding(20)
        }
        .onReceive(store.expirations) { ids in
            results.removeAll { ids.contains($0.id) }
        }
        .task(id: Query(words: words, revision: store.searchRevision)) {
            // Waits for a pause in typing before asking the core.
            try? await Task.sleep(for: .milliseconds(200))
            guard !Task.isCancelled else { return }
            do {
                let matches = try await store.search(words)
                guard !Task.isCancelled else { return }
                results = matches
                error = nil
            } catch {
                guard !Task.isCancelled else { return }
                results = []
                self.error = userMessage(for: error)
            }
            searched = true
        }
    }

    /// "Lab PC, Today 3:12 PM, to you only".
    private func heading(_ message: Message) -> String {
        [message.fromName, "\(Format.day(message.atMs)) \(Format.time(message.atMs))", Format.directMark(message)]
            .compactMap(\.self)
            .joined(separator: ", ")
    }
}
