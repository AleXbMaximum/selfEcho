import AVFoundation
import CoreGraphics
import Foundation
import SelfEchoCore
import UniformTypeIdentifiers

/// Makes what a video message carries so its card shows before the file arrives: the size and
/// length from `AVURLAsset` and a poster from `AVAssetImageGenerator`, within the same limits as
/// an image preview.
public enum VideoPreviewMaker {
    /// `nil` when the file is not a movie, or AVFoundation cannot read its size, length or a frame.
    /// Such a video is still sent, as a plain file: the core knows it as a video by its name.
    public static func preview(ofFileAt url: URL) async -> VideoPreview? {
        guard let type = UTType(filenameExtension: url.pathExtension), type.conforms(to: .movie) else { return nil }
        let asset = AVURLAsset(url: url)
        do {
            guard let track = try await asset.loadTracks(withMediaType: .video).first else { return nil }
            let (natural, transform) = try await track.load(.naturalSize, .preferredTransform)
            let duration = try await asset.load(.duration)
            let shown = natural.applying(transform)
            let width = abs(shown.width).rounded()
            let height = abs(shown.height).rounded()
            guard width >= 1, height >= 1, duration.isNumeric, duration.seconds > 0 else { return nil }

            let generator = AVAssetImageGenerator(asset: asset)
            generator.appliesPreferredTrackTransform = true
            let side = CGFloat(ImagePreviewMaker.maxSide)
            generator.maximumSize = CGSize(width: side, height: side)
            // The very first frame is often black, before a fade in.
            let at = CMTime(seconds: min(1, duration.seconds / 4), preferredTimescale: 600)
            let frame = try await generator.image(at: at).image
            guard let poster = poster(of: frame) else { return nil }
            return VideoPreview(
                width: UInt32(width), height: UInt32(height),
                durationMs: UInt64((duration.seconds * 1000).rounded()), poster: poster
            )
        } catch {
            return nil
        }
    }

    /// The frame as JPEG within `ImagePreviewMaker.maxBytes`, smaller each time it does not fit.
    static func poster(of frame: CGImage) -> Data? {
        var side = min(ImagePreviewMaker.maxSide, max(frame.width, frame.height))
        while side >= ImagePreviewMaker.smallestSide {
            guard let scaled = scaled(frame, longerSide: side) else { return nil }
            if let bytes = ImagePreviewMaker.encode(scaled) { return bytes }
            side = side * 3 / 4
        }
        return nil
    }

    private static func scaled(_ image: CGImage, longerSide side: Int) -> CGImage? {
        let longer = max(image.width, image.height)
        guard longer > side else { return image }
        let factor = Double(side) / Double(longer)
        let width = max(1, Int((Double(image.width) * factor).rounded()))
        let height = max(1, Int((Double(image.height) * factor).rounded()))
        guard let space = CGColorSpace(name: CGColorSpace.sRGB), let context = CGContext(
            data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
            space: space, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue
        ) else { return nil }
        context.interpolationQuality = .high
        context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
        return context.makeImage()
    }
}

/// What a file is sent with: an image preview, a video's poster and size, or nothing.
public enum FilePreviewMaker {
    /// Throws when an image cannot be previewed; a video that cannot be read goes as a plain file.
    public static func preview(ofFileAt url: URL) async throws -> FilePreview? {
        if let image = try ImagePreviewMaker.preview(ofFileAt: url) { return .image(image) }
        return await VideoPreviewMaker.preview(ofFileAt: url).map(FilePreview.video)
    }
}
