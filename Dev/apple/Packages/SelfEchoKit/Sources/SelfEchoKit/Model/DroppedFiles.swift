#if os(macOS)
import Foundation
import UniformTypeIdentifiers

/// Providers finish independently. Do not start sending until every slot has a file URL.
public enum DroppedFiles {
    public struct Failure: LocalizedError {
        let reason: String
        public var errorDescription: String? { "Nothing was sent. \(reason)" }
    }

    @MainActor
    public static func load(_ providers: [NSItemProvider], then deliver: @escaping @MainActor (Result<[URL], Failure>) -> Void) {
        guard !providers.isEmpty, providers.allSatisfy({ $0.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier) }) else {
            deliver(.failure(Failure(reason: "Only files can be dropped here.")))
            return
        }
        var entries = [URL?](repeating: nil, count: providers.count)
        var remaining = providers.count
        let finish: @MainActor @Sendable (Int, URL?, String?) -> Void = { index, url, error in
            guard remaining > 0, entries[index] == nil else { return }
            guard let url, url.isFileURL, error == nil else {
                remaining = 0
                let detail = error ?? "The item has no file URL."
                deliver(.failure(Failure(reason: "Could not read item \(index + 1). \(detail)")))
                return
            }
            entries[index] = url
            remaining -= 1
            if remaining == 0 { deliver(.success(entries.compactMap { $0 })) }
        }
        for (index, provider) in providers.enumerated() {
            _ = provider.loadObject(ofClass: URL.self) { url, error in
                Task { @MainActor in finish(index, url, error?.localizedDescription) }
            }
        }
    }
}
#endif
