import AppKit
import CoreGraphics
import ScreenCaptureKit

struct DisplayCapture: Sendable {
    /// AppKit global screen frame in points (origin bottom-left).
    let screenFrame: CGRect
    let backingScale: CGFloat
    /// Native Retina backing-pixel image of this display.
    let image: CGImage
    /// Visible window rects in local display points (origin bottom-left, matching NSView).
    let windowRects: [CGRect]
}

enum ScreenCaptureError: LocalizedError, Equatable {
    case permissionDenied
    case noDisplays
    case captureFailed(String)

    var errorDescription: String? {
        switch self {
        case .permissionDenied:
            "selfEcho needs Screen Recording permission to take screenshots. Allow it in System Settings → Privacy & Security → Screen & System Audio Recording, then try again."
        case .noDisplays:
            "No active display was found to capture."
        case .captureFailed(let detail):
            "Could not capture the screen. \(detail)"
        }
    }
}

/// Captures a frozen native-resolution snapshot of every attached display using ScreenCaptureKit.
enum ScreenCaptureSession {
    static func captureAllDisplays() async throws -> [DisplayCapture] {
        if !CGPreflightScreenCaptureAccess() {
            CGRequestScreenCaptureAccess()
            throw ScreenCaptureError.permissionDenied
        }

        let content: SCShareableContent
        do {
            content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
        } catch {
            if !CGPreflightScreenCaptureAccess() {
                throw ScreenCaptureError.permissionDenied
            }
            throw ScreenCaptureError.captureFailed(error.localizedDescription)
        }

        let screens: [(id: CGDirectDisplayID, frame: CGRect, scale: CGFloat)] = try await MainActor.run {
            try NSScreen.screens.map { screen in
                guard let id = screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? UInt32 else {
                    throw ScreenCaptureError.captureFailed("macOS did not say which display \(screen.localizedName) is.")
                }
                return (CGDirectDisplayID(id), screen.frame, screen.backingScaleFactor)
            }
        }
        guard !screens.isEmpty else { throw ScreenCaptureError.noDisplays }

        // Quartz window coordinates have origin at the top-left of the primary display (origin 0,0).
        let primaryHeight = screens.first(where: { $0.frame.origin == .zero })?.frame.height ?? screens[0].frame.height
        let allWindows = try frontToBackWindows(primaryHeight: primaryHeight)
        // selfEcho's own windows, such as the half icon at a screen edge, stay out of its
        // screenshots, as they stay out of window picking below.
        let ownPID = ProcessInfo.processInfo.processIdentifier
        let ownWindows = content.windows.filter { $0.owningApplication?.processID == ownPID }

        var captures: [DisplayCapture] = []
        for screen in screens {
            guard let display = content.displays.first(where: { $0.displayID == screen.id }) else {
                throw ScreenCaptureError.captureFailed("A display changed while it was being captured. Try again.")
            }
            let filter = SCContentFilter(display: display, excludingWindows: ownWindows)
            let config = SCStreamConfiguration()
            config.width = max(1, Int((CGFloat(display.width) * screen.scale).rounded()))
            config.height = max(1, Int((CGFloat(display.height) * screen.scale).rounded()))
            config.scalesToFit = false
            config.showsCursor = false
            config.pixelFormat = kCVPixelFormatType_32BGRA
            config.colorSpaceName = CGColorSpace.sRGB

            let image: CGImage
            do {
                image = try await SCScreenshotManager.captureImage(contentFilter: filter, configuration: config)
            } catch {
                throw ScreenCaptureError.captureFailed(error.localizedDescription)
            }

            let localWindows = allWindows.compactMap { globalRect -> CGRect? in
                let clipped = globalRect.intersection(screen.frame)
                guard !clipped.isNull, clipped.width >= 24, clipped.height >= 24 else { return nil }
                return clipped.offsetBy(dx: -screen.frame.minX, dy: -screen.frame.minY)
            }

            captures.append(DisplayCapture(
                screenFrame: screen.frame,
                backingScale: screen.scale,
                image: image,
                windowRects: localWindows
            ))
        }
        return captures
    }

    static func openScreenRecordingSettings() {
        if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture") {
            NSWorkspace.shared.open(url)
        }
    }

    /// Queries WindowServer directly in guaranteed front-to-back z-order, skipping invisible helper
    /// windows and system chrome overlays.
    private static func frontToBackWindows(primaryHeight: CGFloat) throws -> [CGRect] {
        guard let list = CGWindowListCopyWindowInfo(
            [.optionOnScreenOnly, .excludeDesktopElements],
            kCGNullWindowID
        ) as? [[String: Any]] else {
            throw ScreenCaptureError.captureFailed("macOS did not list the open windows.")
        }
        let ownPID = ProcessInfo.processInfo.processIdentifier
        let ignoredOwners: Set<String> = [
            "Window Server", "Dock", "Control Center", "Notification Center", "Wallpaper", "Spotlight",
        ]
        var rects: [CGRect] = []
        for entry in list {
            guard let layer = entry[kCGWindowLayer as String] as? Int, layer == 0,
                  let pid = entry[kCGWindowOwnerPID as String] as? pid_t, pid != ownPID
            else { continue }
            if let alpha = entry[kCGWindowAlpha as String] as? Double, alpha <= 0.01 { continue }
            if let onscreen = entry[kCGWindowIsOnscreen as String] as? Bool, !onscreen { continue }
            if let owner = entry[kCGWindowOwnerName as String] as? String, ignoredOwners.contains(owner) {
                continue
            }
            guard let boundsDict = entry[kCGWindowBounds as String] as? NSDictionary,
                  let quartzRect = CGRect(dictionaryRepresentation: boundsDict),
                  quartzRect.width >= 48, quartzRect.height >= 48
            else { continue }

            let appKitRect = CGRect(
                x: quartzRect.minX,
                y: primaryHeight - quartzRect.maxY,
                width: quartzRect.width,
                height: quartzRect.height
            )
            rects.append(appKitRect)
        }
        return rects
    }
}
