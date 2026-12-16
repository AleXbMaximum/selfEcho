import AVFoundation
import CoreGraphics
import Foundation
import ImageIO
@testable import SelfEchoKit
import Testing
import UniformTypeIdentifiers

struct PreviewTests {
    struct Case {
        let name: String
        let width: Int
        let height: Int
        let orientation: Int
        let transparent: Bool
        let expectedSize: (UInt32, UInt32)
        let expectedType: UTType
    }

    static let cases: [Case] = [
        Case(name: "a large noisy photo", width: 6000, height: 4000, orientation: 1, transparent: false,
             expectedSize: (6000, 4000), expectedType: .jpeg),
        Case(name: "a photo taken sideways", width: 3000, height: 1000, orientation: 6, transparent: false,
             expectedSize: (1000, 3000), expectedType: .jpeg),
        Case(name: "a small transparent drawing", width: 200, height: 100, orientation: 1, transparent: true,
             expectedSize: (200, 100), expectedType: .png),
        Case(name: "a large transparent picture of noise", width: 2000, height: 2000, orientation: 1, transparent: true,
             expectedSize: (2000, 2000), expectedType: .jpeg),
    ]

    @Test func previewsFitTheLimits() throws {
        for testCase in Self.cases {
            let data = try Self.encoded(testCase)
            let preview = try #require(try ImagePreviewMaker.preview(ofData: data), "\(testCase.name)")
            #expect(preview.width == testCase.expectedSize.0 && preview.height == testCase.expectedSize.1, "\(testCase.name)")
            #expect(preview.bytes.count <= ImagePreviewMaker.maxBytes, "\(testCase.name): \(preview.bytes.count) bytes")
            let source = try #require(CGImageSourceCreateWithData(preview.bytes as CFData, nil))
            let type = try #require(CGImageSourceGetType(source).flatMap { UTType($0 as String) })
            #expect(type == testCase.expectedType, "\(testCase.name)")
            let image = try #require(CGImageSourceCreateImageAtIndex(source, 0, nil))
            #expect(max(image.width, image.height) <= ImagePreviewMaker.maxSide, "\(testCase.name)")
            let shownWide = testCase.expectedSize.0 >= testCase.expectedSize.1
            #expect((image.width >= image.height) == shownWide, "\(testCase.name): preview is turned like the image")
        }
    }

    @Test func notAnImage() throws {
        #expect(try ImagePreviewMaker.preview(ofData: Data("plain text".utf8)) == nil)
    }

    struct VideoCase {
        let name: String
        let width: Int
        let height: Int
        /// Turns the picture as it plays, as a phone filming upright does.
        let upright: Bool
        let shown: (UInt32, UInt32)
    }

    static let videoCases: [VideoCase] = [
        VideoCase(name: "a landscape video", width: 1280, height: 720, upright: false, shown: (1280, 720)),
        VideoCase(name: "a video filmed upright", width: 1280, height: 720, upright: true, shown: (720, 1280)),
    ]

    @Test func videoPreviewsFitTheLimits() async throws {
        let folder = FileManager.default.temporaryDirectory.appending(path: "SelfEchoKitTests-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        for testCase in Self.videoCases {
            let url = folder.appending(path: "\(testCase.width)x\(testCase.height)-\(testCase.upright).mov")
            try await Self.writeVideo(testCase, frames: 30, to: url)
            let preview = try #require(await VideoPreviewMaker.preview(ofFileAt: url), "\(testCase.name)")
            #expect(preview.width == testCase.shown.0 && preview.height == testCase.shown.1, "\(testCase.name)")
            #expect((900...1100).contains(preview.durationMs), "\(testCase.name): \(preview.durationMs) ms")
            #expect(preview.poster.count <= ImagePreviewMaker.maxBytes, "\(testCase.name)")
            let source = try #require(CGImageSourceCreateWithData(preview.poster as CFData, nil))
            let image = try #require(CGImageSourceCreateImageAtIndex(source, 0, nil))
            #expect(max(image.width, image.height) <= ImagePreviewMaker.maxSide, "\(testCase.name)")
            #expect((image.width >= image.height) == (testCase.shown.0 >= testCase.shown.1),
                    "\(testCase.name): poster is turned like the video")
        }
    }

    /// Such files are still sent, as plain files.
    @Test func notAVideoItCanRead() async throws {
        let folder = FileManager.default.temporaryDirectory.appending(path: "SelfEchoKitTests-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        for name in ["broken.mp4", "notes.txt"] {
            let url = folder.appending(path: name)
            try Data("not a video".utf8).write(to: url)
            #expect(await VideoPreviewMaker.preview(ofFileAt: url) == nil, "\(name)")
            #expect(try await FilePreviewMaker.preview(ofFileAt: url) == nil, "\(name)")
        }
    }

    /// One second of H.264 at 30 frames a second, each frame a different color.
    static func writeVideo(_ testCase: VideoCase, frames: Int, to url: URL) async throws {
        let writer = try AVAssetWriter(outputURL: url, fileType: .mov)
        let input = AVAssetWriterInput(mediaType: .video, outputSettings: [
            AVVideoCodecKey: AVVideoCodecType.h264, AVVideoWidthKey: testCase.width, AVVideoHeightKey: testCase.height,
        ])
        input.expectsMediaDataInRealTime = false
        if testCase.upright { input.transform = CGAffineTransform(rotationAngle: .pi / 2) }
        let adaptor = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: input, sourcePixelBufferAttributes: [
            kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
            kCVPixelBufferWidthKey as String: testCase.width, kCVPixelBufferHeightKey as String: testCase.height,
        ])
        writer.add(input)
        #expect(writer.startWriting(), "\(writer.error.map(String.init(describing:)) ?? "")")
        writer.startSession(atSourceTime: .zero)
        for frame in 0..<frames {
            while !input.isReadyForMoreMediaData { try await Task.sleep(for: .milliseconds(2)) }
            let pool = try #require(adaptor.pixelBufferPool)
            var made: CVPixelBuffer?
            CVPixelBufferPoolCreatePixelBuffer(nil, pool, &made)
            let buffer = try #require(made)
            CVPixelBufferLockBaseAddress(buffer, [])
            let base = try #require(CVPixelBufferGetBaseAddress(buffer))
            memset(base, Int32(frame * 8 % 256), CVPixelBufferGetDataSize(buffer))
            CVPixelBufferUnlockBaseAddress(buffer, [])
            #expect(adaptor.append(buffer, withPresentationTime: CMTime(value: Int64(frame), timescale: 30)))
        }
        input.markAsFinished()
        await writer.finishWriting()
        #expect(writer.status == .completed, "\(writer.error.map(String.init(describing:)) ?? "")")
    }

    /// Random pixels, the worst case for compression.
    static func encoded(_ testCase: Case) throws -> Data {
        let width = testCase.width
        let height = testCase.height
        var generator = SystemRandomNumberGenerator()
        var pixels = [UInt8](repeating: 0, count: width * height * 4)
        for index in stride(from: 0, to: pixels.count, by: 4) {
            if testCase.transparent && testCase.width < 1000 {
                let inside = (index / 4) % width < width / 2
                pixels[index] = inside ? 200 : 0
                pixels[index + 3] = inside ? 255 : 0
            } else {
                pixels[index] = UInt8.random(in: 0...255, using: &generator)
                pixels[index + 1] = UInt8.random(in: 0...255, using: &generator)
                pixels[index + 2] = UInt8.random(in: 0...255, using: &generator)
                pixels[index + 3] = testCase.transparent ? UInt8.random(in: 0...255, using: &generator) : 255
            }
        }
        let alpha: CGImageAlphaInfo = testCase.transparent ? .premultipliedLast : .noneSkipLast
        let context = try #require(CGContext(
            data: &pixels, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
            space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: alpha.rawValue
        ))
        let image = try #require(context.makeImage())
        let data = NSMutableData()
        let type = testCase.transparent ? UTType.png : UTType.jpeg
        let destination = try #require(CGImageDestinationCreateWithData(data, type.identifier as CFString, 1, nil))
        CGImageDestinationAddImage(destination, image, [kCGImagePropertyOrientation: testCase.orientation] as CFDictionary)
        #expect(CGImageDestinationFinalize(destination))
        return data as Data
    }
}
