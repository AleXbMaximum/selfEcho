#if os(macOS)
import AppKit
import SelfEchoCore
import SelfEchoKit
import Testing
import UniformTypeIdentifiers

@MainActor
struct InteractionTests {
    @Test func draftsAreIndependentOfEditorLifetimeAndDeviceName() {
        let first = Conversation.with(device: "first")
        let second = Conversation.with(device: "second")
        var drafts = ConversationDrafts()
        drafts[first] = "Unsent"
        drafts[.all] = "For everyone"
        #expect(drafts[second].isEmpty)
        drafts[second] = "Other device"
        #expect(drafts[first] == "Unsent")
        drafts[first] = ""
        #expect(drafts[.all] == "For everyone")
        #expect(drafts[second] == "Other device")
        #expect(drafts[first].isEmpty)
    }

    @Test func providersPreserveOrderAndNeverReturnAPartialBatch() async throws {
        for fail in [false, true] {
            let providers = (1...3).map { index in
                let provider = NSItemProvider()
                let url = FileManager.default.temporaryDirectory.appending(path: "item-\(index)")
                provider.registerDataRepresentation(forTypeIdentifier: UTType.fileURL.identifier, visibility: .all) { complete in
                    if index == 2 && fail {
                        complete(nil, CocoaError(.fileReadNoPermission))
                    } else if index == 1 {
                        let data = url.dataRepresentation
                        DispatchQueue.global().asyncAfter(deadline: .now() + 0.05) {
                            complete(data, nil)
                        }
                    } else {
                        complete(url.dataRepresentation, nil)
                    }
                    return nil
                }
                return provider
            }
            let result = await withCheckedContinuation { continuation in
                DroppedFiles.load(providers) { continuation.resume(returning: $0) }
            }
            switch result {
            case .success(let urls):
                #expect(!fail)
                #expect(urls.map(\.lastPathComponent) == ["item-1", "item-2", "item-3"])
            case .failure(let error):
                #expect(fail)
                #expect(error.localizedDescription.contains("item 2"))
            }
        }
    }

}
#endif
