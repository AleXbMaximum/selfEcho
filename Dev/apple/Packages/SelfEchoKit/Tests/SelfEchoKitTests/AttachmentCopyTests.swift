#if os(macOS)
import AppKit
import SelfEchoCore
@testable import SelfEchoKit
import Testing

@MainActor
struct AttachmentCopyTests {
    private func local(_ id: String, at url: URL, kind: FileKind) -> Message {
        var result = message(id, at: 0)
        let info = ImageInfo(width: 1, height: 1, preview: Data(), text: nil, markdown: nil)
        result.content = .file(file: FileCard(
            hash: id, name: url.lastPathComponent, size: 1000, kind: kind,
            image: kind == .image ? info : nil, video: nil,
            here: .yes(path: url.path), holders: [], canGet: false
        ))
        return result
    }

    @Test func selectionRequiresEveryOriginal() {
        let photo = local("photo", at: URL(filePath: "/photo.jpg"), kind: .image)
        let file = local("notes", at: URL(filePath: "/notes.pdf"), kind: .pdf)
        let cases: [([Message], AttachmentCopy?)] = [
            ([], nil), ([file], .files(["notes"])), ([photo], .image("photo")),
            ([file, photo], .files(["notes", "photo"])), ([photo, message("text", at: 1)], nil),
            ([imageMessage("remote", at: 1)], nil), ([file, imageMessage("remote", at: 1)], nil),
        ]
        for (messages, expected) in cases {
            #expect(AttachmentCopy.preferred(for: messages) == expected)
        }
    }

    @Test func nativeClipboardContainsFilesOrUprightOriginalPixels() async throws {
        let board = NSPasteboard.withUniqueName()
        defer { board.releaseGlobally() }
        let folder = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let jpg = folder.appending(path: "photo #1.jpg")
        let pdf = folder.appending(path: "notes.pdf")
        let original = try PreviewTests.encoded(.init(
            name: "photo", width: 1000, height: 300, orientation: 6, transparent: false,
            expectedSize: (300, 1000), expectedType: .jpeg
        ))
        try original.write(to: jpg)
        try Data("notes".utf8).write(to: pdf)
        let photo = local("photo", at: jpg, kind: .image)
        let notes = local("notes", at: pdf, kind: .pdf)
        try await AttachmentCopy.files(["notes", "photo"]).write(to: board) { $0 == "photo" ? photo : notes }
        let urls = try #require(board.readObjects(forClasses: [NSURL.self]) as? [URL])
        #expect(urls.map(\.path) == [pdf.path, jpg.path])
        try await AttachmentCopy.image("photo").write(to: board) { _ in photo }
        for type in [NSPasteboard.PasteboardType.png, .tiff] {
            let data = try #require(board.data(forType: type))
            let image = try #require(NSBitmapImageRep(data: data))
            #expect(image.pixelsWide == 300 && image.pixelsHigh == 1000)
        }
        #expect(board.data(forType: .fileURL) == nil)
        #expect(try Data(contentsOf: jpg) == original)
    }

    @Test func staleSelectionDoesNotReplaceClipboard() async throws {
        let board = NSPasteboard.withUniqueName()
        defer { board.releaseGlobally() }
        board.setString("previous", forType: .string)
        let gone = imageMessage("gone", at: 2)
        let requests: [AttachmentCopy] = [.files(["first", "gone"]), .image("gone")]
        for request in requests {
            do {
                try await request.write(to: board) { id in
                    id == "gone" ? gone : local(id, at: URL(filePath: "/test.pdf"), kind: .pdf)
                }
                Issue.record("A preview cannot be copied as the original.")
            } catch {
                #expect(board.string(forType: .string) == "previous")
            }
        }
    }
}
#endif
