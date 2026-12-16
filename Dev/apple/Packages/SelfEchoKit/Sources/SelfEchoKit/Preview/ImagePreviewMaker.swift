import CoreGraphics
import Foundation
import ImageIO
import SelfEchoCore
import UniformTypeIdentifiers

public enum ImagePreviewError: LocalizedError {
    case unreadable(String)
    case tooLarge(String)

    public var errorDescription: String? {
        switch self {
        case .unreadable(let name):
            return "Could not read the image \(name)."
        case .tooLarge(let name):
            return "Could not make a small enough preview of \(name)."
        }
    }
}

/// Makes the small picture a message carries so an image shows before its file arrives.
///
/// ImageIO thumbnails straight from the source, so a huge image is never decoded whole.
public enum ImagePreviewMaker {
    /// The core's `MAX_PREVIEW_BYTES`; UniFFI does not export constants.
    public static let maxBytes = 64 * 1024
    public static let maxSide = 640
    static let smallestSide = 80
    static let jpegQualities: [Double] = [0.8, 0.7, 0.6, 0.5, 0.4, 0.3]

    /// `nil` when the file is not an image ImageIO can read.
    public static func preview(ofFileAt url: URL) throws -> ImagePreview? {
        guard let type = UTType(filenameExtension: url.pathExtension), type.conforms(to: .image),
              let source = CGImageSourceCreateWithURL(url as CFURL, sourceOptions) else { return nil }
        return try preview(of: source, name: url.lastPathComponent)
    }

    /// `nil` when the bytes are not an image ImageIO can read.
    public static func preview(ofData data: Data) throws -> ImagePreview? {
        guard let source = CGImageSourceCreateWithData(data as CFData, sourceOptions),
              CGImageSourceGetType(source) != nil else { return nil }
        return try preview(of: source, name: "the pasted image")
    }

    private static var sourceOptions: CFDictionary {
        [kCGImageSourceShouldCache: false] as CFDictionary
    }

    static func preview(of source: CGImageSource, name: String) throws -> ImagePreview? {
        guard CGImageSourceGetCount(source) > 0,
              let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
              let width = properties[kCGImagePropertyPixelWidth] as? Int,
              let height = properties[kCGImagePropertyPixelHeight] as? Int,
              width > 0, height > 0 else { return nil }
        // EXIF orientations 5 to 8 turn the picture a quarter, swapping its sides.
        let orientation = properties[kCGImagePropertyOrientation] as? UInt32
        let turned = orientation.map { (5...8).contains($0) } ?? false
        let shownWidth = turned ? height : width
        let shownHeight = turned ? width : height

        var side = maxSide
        while side >= smallestSide {
            guard let thumbnail = thumbnail(of: source, side: side) else {
                throw ImagePreviewError.unreadable(name)
            }
            if let bytes = encode(thumbnail) {
                return ImagePreview(width: UInt32(shownWidth), height: UInt32(shownHeight), bytes: bytes)
            }
            side = side * 3 / 4
        }
        throw ImagePreviewError.tooLarge(name)
    }

    private static func thumbnail(of source: CGImageSource, side: Int) -> CGImage? {
        let options = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceThumbnailMaxPixelSize: side,
            kCGImageSourceShouldCacheImmediately: true,
        ] as CFDictionary
        return CGImageSourceCreateThumbnailAtIndex(source, 0, options)
    }

    /// PNG keeps transparency when it fits; otherwise JPEG at falling quality. `nil` when no
    /// quality fits `maxBytes`.
    static func encode(_ image: CGImage) -> Data? {
        if isTransparent(image), let png = write(image, as: .png, quality: nil), png.count <= maxBytes {
            return png
        }
        guard let opaque = flattened(image) else { return nil }
        for quality in jpegQualities {
            if let jpeg = write(opaque, as: .jpeg, quality: quality), jpeg.count <= maxBytes {
                return jpeg
            }
        }
        return nil
    }

    private static func write(_ image: CGImage, as type: UTType, quality: Double?) -> Data? {
        let data = NSMutableData()
        guard let destination = CGImageDestinationCreateWithData(data, type.identifier as CFString, 1, nil) else {
            return nil
        }
        var options: [CFString: Any] = [:]
        if let quality { options[kCGImageDestinationLossyCompressionQuality] = quality }
        CGImageDestinationAddImage(destination, image, options as CFDictionary)
        guard CGImageDestinationFinalize(destination) else { return nil }
        return data as Data
    }

    static func isTransparent(_ image: CGImage) -> Bool {
        switch image.alphaInfo {
        case .none, .noneSkipFirst, .noneSkipLast:
            return false
        default:
            break
        }
        let width = image.width
        let height = image.height
        var pixels = [UInt8](repeating: 0, count: width * height * 4)
        let drawn = pixels.withUnsafeMutableBytes { buffer -> Bool in
            guard let context = CGContext(
                data: buffer.baseAddress, width: width, height: height, bitsPerComponent: 8,
                bytesPerRow: width * 4, space: CGColorSpaceCreateDeviceRGB(),
                bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
            ) else { return false }
            context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
            return true
        }
        guard drawn else { return false }
        return stride(from: 3, to: pixels.count, by: 4).contains { pixels[$0] < 255 }
    }

    /// JPEG has no alpha; transparent parts would turn black, so they go on white.
    private static func flattened(_ image: CGImage) -> CGImage? {
        let width = image.width
        let height = image.height
        guard let space = CGColorSpace(name: CGColorSpace.sRGB), let context = CGContext(
            data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
            space: space,
            bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue
        ) else { return nil }
        let rect = CGRect(x: 0, y: 0, width: width, height: height)
        context.setFillColor(CGColor(red: 1, green: 1, blue: 1, alpha: 1))
        context.fill(rect)
        context.draw(image, in: rect)
        return context.makeImage()
    }
}
