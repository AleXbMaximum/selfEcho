import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

public enum ScreenshotScale: String, Codable, CaseIterable, Sendable {
    /// Keep every physical pixel (2x/3x Retina on macOS, HiDPI on Windows).
    case native
    /// Downscale cleanly to 1x logical screen points to reduce file size.
    case logical1x

    public var title: String {
        switch self {
        case .native: "Native (Retina)"
        case .logical1x: "Standard (1x)"
        }
    }
}

public enum ScreenshotPreset: String, Codable, CaseIterable, Sendable {
    case lossless
    case high
    case balanced
    case compact
    case custom

    public var title: String {
        switch self {
        case .lossless: "Lossless (PNG)"
        case .high: "High (JPEG 92%)"
        case .balanced: "Balanced (JPEG 80%)"
        case .compact: "Compact (JPEG 65%)"
        case .custom: "Custom JPEG"
        }
    }

    public var defaultQuality: Int? {
        switch self {
        case .lossless: nil
        case .high: 92
        case .balanced: 80
        case .compact: 65
        case .custom: nil
        }
    }
}

/// Device-local screenshot quality, resolution, and automatic OCR preferences.
public struct ScreenshotSettings: Codable, Equatable, Sendable {
    public static let minJpegQuality = 60
    public static let maxJpegQuality = 100

    public var scale: ScreenshotScale = .native
    public var preset: ScreenshotPreset = .lossless
    public var jpegQuality: Int = 92
    public var autoOcrScreenshots: Bool = true
    public var autoOcrPastedImages: Bool = true

    public init(
        scale: ScreenshotScale = .native,
        preset: ScreenshotPreset = .lossless,
        jpegQuality: Int = 92,
        autoOcrScreenshots: Bool = true,
        autoOcrPastedImages: Bool = true
    ) {
        self.scale = scale
        self.preset = preset
        self.jpegQuality = Self.clampQuality(jpegQuality)
        self.autoOcrScreenshots = autoOcrScreenshots
        self.autoOcrPastedImages = autoOcrPastedImages
    }

    public static func clampQuality(_ value: Int) -> Int {
        min(maxJpegQuality, max(minJpegQuality, value))
    }

    public var isLossless: Bool {
        preset == .lossless
    }

    public var effectiveJpegQuality: Int {
        if let fixed = preset.defaultQuality { return fixed }
        return Self.clampQuality(jpegQuality)
    }

    public var fileExtension: String {
        isLossless ? "png" : "jpg"
    }

    public mutating func applyPreset(_ next: ScreenshotPreset) {
        preset = next
        if let fixed = next.defaultQuality {
            jpegQuality = fixed
        }
    }

    public mutating func setCustomQuality(_ value: Int) {
        jpegQuality = Self.clampQuality(value)
        preset = .custom
    }

    public func shortLabel(backingScale: CGFloat) -> String {
        let scaleText = scale == .native ? "\(Int(max(1, backingScale.rounded())))x" : "1x"
        if isLossless {
            return "PNG · \(scaleText)"
        }
        return "JPG \(effectiveJpegQuality)% · \(scaleText)"
    }
}

public struct EncodedScreenshot: Sendable {
    public let data: Data
    public let width: Int
    public let height: Int
    public let fileExtension: String
}

public enum ScreenshotEncodeError: LocalizedError {
    case invalidImage
    case encodeFailed

    public var errorDescription: String? {
        switch self {
        case .invalidImage: "Could not prepare the captured screenshot."
        case .encodeFailed: "Could not encode the captured screenshot."
        }
    }
}

/// Encodes a captured `CGImage` at native Retina or 1x logical resolution in sRGB.
public enum ScreenshotEncoder {
    public static func encode(
        _ image: CGImage,
        backingScale: CGFloat,
        settings: ScreenshotSettings
    ) throws -> EncodedScreenshot {
        let prepared = try prepare(image, backingScale: backingScale, scale: settings.scale)
        let type: UTType = settings.isLossless ? .png : .jpeg
        let quality: Double? = settings.isLossless ? nil : Double(settings.effectiveJpegQuality) / 100.0
        guard let data = write(prepared, as: type, quality: quality) else {
            throw ScreenshotEncodeError.encodeFailed
        }
        return EncodedScreenshot(
            data: data,
            width: prepared.width,
            height: prepared.height,
            fileExtension: settings.fileExtension
        )
    }

    /// As `Pasteboard.imageName`, e.g. "Screenshot 2026-12-16 at 18.30.12.png".
    public static func filename(at date: Date = Date(), extension ext: String) -> String {
        let day = date.formatted(.iso8601.year().month().day())
        let time = date.formatted(.dateTime.hour(.twoDigits(amPM: .omitted)).minute(.twoDigits).second(.twoDigits))
            .replacingOccurrences(of: ":", with: ".")
        return "Screenshot \(day) at \(time).\(ext)"
    }

    private static func prepare(_ image: CGImage, backingScale: CGFloat, scale: ScreenshotScale) throws -> CGImage {
        let targetWidth: Int
        let targetHeight: Int
        if scale == .logical1x, backingScale > 1.01 {
            targetWidth = max(1, Int((CGFloat(image.width) / backingScale).rounded()))
            targetHeight = max(1, Int((CGFloat(image.height) / backingScale).rounded()))
        } else {
            targetWidth = image.width
            targetHeight = image.height
        }
        // Normalize into opaque sRGB so Display P3/HDR captures look accurate on Windows and PNGs omit alpha.
        guard let space = CGColorSpace(name: CGColorSpace.sRGB),
              let context = CGContext(
                  data: nil,
                  width: targetWidth,
                  height: targetHeight,
                  bitsPerComponent: 8,
                  bytesPerRow: 0,
                  space: space,
                  bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue
              )
        else {
            throw ScreenshotEncodeError.invalidImage
        }
        context.interpolationQuality = .high
        let rect = CGRect(x: 0, y: 0, width: targetWidth, height: targetHeight)
        context.setFillColor(CGColor(red: 1, green: 1, blue: 1, alpha: 1))
        context.fill(rect)
        context.draw(image, in: rect)
        guard let result = context.makeImage() else {
            throw ScreenshotEncodeError.invalidImage
        }
        return result
    }

    private static func write(_ image: CGImage, as type: UTType, quality: Double?) -> Data? {
        let data = NSMutableData()
        guard let destination = CGImageDestinationCreateWithData(data, type.identifier as CFString, 1, nil) else {
            return nil
        }
        var options: [CFString: Any] = [:]
        if let quality {
            options[kCGImageDestinationLossyCompressionQuality] = quality
        }
        CGImageDestinationAddImage(destination, image, options as CFDictionary)
        guard CGImageDestinationFinalize(destination) else { return nil }
        return data as Data
    }
}
