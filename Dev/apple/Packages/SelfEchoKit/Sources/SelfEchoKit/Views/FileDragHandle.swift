#if os(macOS)
import AppKit
import SwiftUI

/// The card forwards inside the app. Its handle only offers an external copy.
struct FileDragHandle: NSViewRepresentable {
    let url: URL
    let report: @MainActor (String) -> Void

    func makeNSView(context: Context) -> Handle {
        let view = Handle()
        view.image = NSImage(systemSymbolName: "arrow.up.forward.square", accessibilityDescription: "Drag file to another app")
        view.imageScaling = .scaleNone
        return view
    }

    func updateNSView(_ view: Handle, context: Context) {
        view.url = url
        view.report = report
    }

    final class Handle: NSImageView, NSDraggingSource {
        var url: URL?
        var report: (@MainActor (String) -> Void)?

        override func mouseDown(with event: NSEvent) {}

        override func mouseDragged(with event: NSEvent) {
            guard let url, FileManager.default.fileExists(atPath: url.path) else {
                report?("The file is no longer here.")
                return
            }
            let item = NSDraggingItem(pasteboardWriter: url as NSURL)
            item.setDraggingFrame(bounds, contents: NSWorkspace.shared.icon(forFile: url.path))
            beginDraggingSession(with: [item], event: event, source: self)
        }

        func draggingSession(_ session: NSDraggingSession, sourceOperationMaskFor context: NSDraggingContext) -> NSDragOperation {
            context == .outsideApplication ? .copy : []
        }
    }
}
#endif
