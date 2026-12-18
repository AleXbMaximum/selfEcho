import CoreGraphics
import Foundation
import ImageIO
import SelfEchoCore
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

/// The core decides what each preset encodes at; the Mac names them and saves them by name.
extension ScreenshotPreset {
    public static let allCases: [ScreenshotPreset] = [.lossless, .high, .balanced, .compact, .custom]

    public var title: String {
        switch self {
        case .lossless: "Lossless (PNG)"
        case .high: "High (JPEG \(fixedQuality)%)"
        case .balanced: "Balanced (JPEG \(fixedQuality)%)"
        case .compact: "Compact (JPEG \(fixedQuality)%)"
        case .custom: "Custom JPEG"
        }
    }

    /// What a JPEG preset other than custom encodes at; the core refuses only a custom quality.
    var fixedQuality: UInt8 {
        guard let quality = try? screenshotJpegQuality(preset: self, custom: 0) else {
            preconditionFailure("The core gives \(storedName) no JPEG quality of its own.")
        }
        return quality
    }

    /// As earlier versions saved it too.
    var storedName: String {
        switch self {
        case .lossless: "lossless"
        case .high: "high"
        case .balanced: "balanced"
        case .compact: "compact"
        case .custom: "custom"
        }
    }
}

/// Device-local screenshot quality, resolution, and automatic OCR preferences.
public struct ScreenshotSettings: Codable, Equatable, Sendable {
    /// The qualities a custom preset may have, as the core allows.
    public static let customQualities: ClosedRange<UInt8> = {
        let range = customJpegQualityRange()
        return range.lowest...range.highest
    }()

    public var scale: ScreenshotScale = .native
    public private(set) var preset: ScreenshotPreset = .lossless
    /// What `.custom` encodes at, starting at High's as on Windows. Choosing another JPEG preset
    /// moves it there, so a custom quality starts from the last one used.
    public private(set) var customQuality: UInt8 = ScreenshotPreset.high.fixedQuality
    /// The JPEG quality `preset` encodes at, or `nil` for PNG.
    public private(set) var jpegQuality: UInt8?
    public var autoOcrScreenshots: Bool = true
    public var autoOcrPastedImages: Bool = true
    public var autoOcrReceivedImages: Bool = true

    public init() {}

    private enum CodingKeys: String, CodingKey {
        case scale, preset, jpegQuality, autoOcrScreenshots, autoOcrPastedImages, autoOcrReceivedImages
    }

    /// A field missing from what an older version saved keeps its default, so adding a setting
    /// never resets the others. A custom quality the core does not allow is an error.
    public init(from decoder: any Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        scale = try container.decodeIfPresent(ScreenshotScale.self, forKey: .scale) ?? scale
        if let name = try container.decodeIfPresent(String.self, forKey: .preset) {
            guard let stored = ScreenshotPreset.allCases.first(where: { $0.storedName == name }) else {
                throw DecodingError.dataCorruptedError(
                    forKey: .preset, in: container, debugDescription: "There is no screenshot preset \"\(name)\"."
                )
            }
            preset = stored
        }
        customQuality = try container.decodeIfPresent(UInt8.self, forKey: .jpegQuality) ?? customQuality
        jpegQuality = try screenshotJpegQuality(preset: preset, custom: customQuality)
        autoOcrScreenshots = try container.decodeIfPresent(Bool.self, forKey: .autoOcrScreenshots)
            ?? autoOcrScreenshots
        autoOcrPastedImages = try container.decodeIfPresent(Bool.self, forKey: .autoOcrPastedImages)
            ?? autoOcrPastedImages
        autoOcrReceivedImages = try container.decodeIfPresent(Bool.self, forKey: .autoOcrReceivedImages)
            ?? autoOcrReceivedImages
    }

    public func encode(to encoder: any Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(scale, forKey: .scale)
        try container.encode(preset.storedName, forKey: .preset)
        try container.encode(customQuality, forKey: .jpegQuality)
        try container.encode(autoOcrScreenshots, forKey: .autoOcrScreenshots)
        try container.encode(autoOcrPastedImages, forKey: .autoOcrPastedImages)
        try container.encode(autoOcrReceivedImages, forKey: .autoOcrReceivedImages)
    }

    public var isLossless: Bool {
        jpegQuality == nil
    }

    /// Where a quality slider stands: the preset's quality, or the custom one for PNG.
    public var sliderQuality: UInt8 {
        jpegQuality ?? customQuality
    }

    public var fileExtension: String {
        isLossless ? "png" : "jpg"
    }

    public mutating func applyPreset(_ next: ScreenshotPreset) throws {
        let quality = try screenshotJpegQuality(preset: next, custom: customQuality)
        preset = next
        jpegQuality = quality
        if let quality { customQuality = quality }
    }

    public mutating func setCustomQuality(_ value: UInt8) throws {
        jpegQuality = try screenshotJpegQuality(preset: .custom, custom: value)
        preset = .custom
        customQuality = value
    }

    public func shortLabel(backingScale: CGFloat) -> String {
        let scaleText = scale == .native ? "\(Int(max(1, backingScale.rounded())))x" : "1x"
        guard let jpegQuality else { return "PNG · \(scaleText)" }
        return "JPG \(jpegQuality)% · \(scaleText)"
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
    /// Runs off the main actor. A 5K capture takes long enough that a cancelled caller stops it
    /// between steps.
    @concurrent
    public static func encode(
        _ image: CGImage,
        backingScale: CGFloat,
        settings: ScreenshotSettings
    ) async throws -> EncodedScreenshot {
        try Task.checkCancellation()
        let prepared = try prepare(image, backingScale: backingScale, scale: settings.scale)
        try Task.checkCancellation()
        let type: UTType = settings.isLossless ? .png : .jpeg
        let quality = settings.jpegQuality.map { Double($0) / 100 }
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
