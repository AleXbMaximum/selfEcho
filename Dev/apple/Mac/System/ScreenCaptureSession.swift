import AppKit
import CoreGraphics
import ScreenCaptureKit

struct DisplayCapture: Sendable {
    let displayID: CGDirectDisplayID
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

        let screensInfo: [(id: CGDirectDisplayID, frame: CGRect, scale: CGFloat)] = await MainActor.run {
            NSScreen.screens.compactMap { screen in
                guard let id = screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? UInt32 else {
                    return nil
                }
                return (CGDirectDisplayID(id), screen.frame, screen.backingScaleFactor)
            }
        }
        guard !screensInfo.isEmpty else { throw ScreenCaptureError.noDisplays }

        // Quartz window coordinates have origin at the top-left of the primary display (origin 0,0).
        let primaryHeight = screensInfo.first(where: { $0.frame.origin == .zero })?.frame.height
            ?? screensInfo[0].frame.height
        let allWindows = frontToBackWindows(primaryHeight: primaryHeight)

        var captures: [DisplayCapture] = []
        for info in screensInfo {
            guard let scDisplay = content.displays.first(where: { $0.displayID == info.id }) else { continue }
            let filter = SCContentFilter(display: scDisplay, excludingWindows: [])
            let config = SCStreamConfiguration()
            config.width = max(1, Int((CGFloat(scDisplay.width) * info.scale).rounded()))
            config.height = max(1, Int((CGFloat(scDisplay.height) * info.scale).rounded()))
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
                let clipped = globalRect.intersection(info.frame)
                guard !clipped.isNull, clipped.width >= 24, clipped.height >= 24 else { return nil }
                return clipped.offsetBy(dx: -info.frame.minX, dy: -info.frame.minY)
            }

            captures.append(DisplayCapture(
                displayID: info.id,
                screenFrame: info.frame,
                backingScale: info.scale,
                image: image,
                windowRects: localWindows
            ))
        }

        guard !captures.isEmpty else { throw ScreenCaptureError.noDisplays }
        return captures
    }

    /// Crops `selectionRect` (in local display points, origin bottom-left) from `capture.image`
    /// at exact native backing pixels.
    static func crop(_ capture: DisplayCapture, localRect: CGRect) -> CGImage? {
        let scale = capture.backingScale
        let imageHeight = CGFloat(capture.image.height)
        let imageWidth = CGFloat(capture.image.width)
        let pxX = (localRect.minX * scale).rounded(.down)
        let pxY = (imageHeight - localRect.maxY * scale).rounded(.down)
        let pxW = (localRect.width * scale).rounded()
        let pxH = (localRect.height * scale).rounded()
        let cropRect = CGRect(x: pxX, y: pxY, width: pxW, height: pxH)
            .intersection(CGRect(x: 0, y: 0, width: imageWidth, height: imageHeight))
        guard !cropRect.isNull, cropRect.width >= 2, cropRect.height >= 2 else { return nil }
        return capture.image.cropping(to: cropRect)
    }

    static func openScreenRecordingSettings() {
        if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture") {
            NSWorkspace.shared.open(url)
        }
    }

    /// Queries WindowServer directly in guaranteed front-to-back z-order, skipping invisible helper
    /// windows and system chrome overlays.
    private static func frontToBackWindows(primaryHeight: CGFloat) -> [CGRect] {
        guard let list = CGWindowListCopyWindowInfo(
            [.optionOnScreenOnly, .excludeDesktopElements],
            kCGNullWindowID
        ) as? [[String: Any]] else {
            return []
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
