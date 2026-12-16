import AVFoundation
import CoreGraphics
import CoreText
import Foundation

/// Real files for the demo's messages, so Play, Quick Look and Show in Finder have something to
/// open: a short video of a beam sweeping, PDFs and a table.
enum DemoMedia {
    static let videoSize = CGSize(width: 640, height: 360)
    static let videoSeconds = 4
    static let framesPerSecond = 30

    /// H.264 in a QuickTime movie.
    static func writeVideo(to url: URL) async throws {
        try? FileManager.default.removeItem(at: url)
        let width = Int(videoSize.width), height = Int(videoSize.height)
        let writer = try AVAssetWriter(outputURL: url, fileType: .mov)
        let input = AVAssetWriterInput(mediaType: .video, outputSettings: [
            AVVideoCodecKey: AVVideoCodecType.h264, AVVideoWidthKey: width, AVVideoHeightKey: height,
        ])
        input.expectsMediaDataInRealTime = false
        let adaptor = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: input, sourcePixelBufferAttributes: [
            kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
            kCVPixelBufferWidthKey as String: width, kCVPixelBufferHeightKey as String: height,
        ])
        writer.add(input)
        guard writer.startWriting() else { throw writer.error ?? CocoaError(.fileWriteUnknown) }
        writer.startSession(atSourceTime: .zero)
        for frame in 0..<(videoSeconds * framesPerSecond) {
            while !input.isReadyForMoreMediaData { try await Task.sleep(for: .milliseconds(2)) }
            guard let pool = adaptor.pixelBufferPool else { throw writer.error ?? CocoaError(.fileWriteUnknown) }
            var made: CVPixelBuffer?
            CVPixelBufferPoolCreatePixelBuffer(nil, pool, &made)
            guard let buffer = made else { throw CocoaError(.fileWriteUnknown) }
            CVPixelBufferLockBaseAddress(buffer, [])
            let context = CGContext(
                data: CVPixelBufferGetBaseAddress(buffer), width: width, height: height, bitsPerComponent: 8,
                bytesPerRow: CVPixelBufferGetBytesPerRow(buffer), space: CGColorSpace(name: CGColorSpace.sRGB)!,
                bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue
            )
            if let context { drawScan(in: context, size: videoSize, at: Double(frame) / Double(framesPerSecond)) }
            CVPixelBufferUnlockBaseAddress(buffer, [])
            guard adaptor.append(buffer, withPresentationTime: CMTime(value: Int64(frame), timescale: Int32(framesPerSecond))) else {
                throw writer.error ?? CocoaError(.fileWriteUnknown)
            }
        }
        input.markAsFinished()
        await writer.finishWriting()
        guard writer.status == .completed else { throw writer.error ?? CocoaError(.fileWriteUnknown) }
    }

    /// One frame of the sweep, for a video that is not here but has a poster.
    static func scanFrame(size: CGSize, at seconds: Double) -> CGImage {
        let context = CGContext(
            data: nil, width: Int(size.width), height: Int(size.height), bitsPerComponent: 8, bytesPerRow: 0,
            space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue
        )!
        drawScan(in: context, size: size, at: seconds)
        return context.makeImage()!
    }

    /// An ultrasound sector with speckle, a bright line sweeping across it, and its time.
    private static func drawScan(in context: CGContext, size: CGSize, at seconds: Double) {
        let scale = size.height / 360
        context.setFillColor(CGColor(gray: 0.04, alpha: 1))
        context.fill(CGRect(origin: .zero, size: size))
        let apex = CGPoint(x: size.width / 2, y: size.height - 24 * scale)
        let radius = size.height - 48 * scale
        let (from, to) = (-CGFloat.pi * 2 / 3, -CGFloat.pi / 3)

        context.saveGState()
        context.move(to: apex)
        context.addArc(center: apex, radius: radius, startAngle: from, endAngle: to, clockwise: false)
        context.closePath()
        context.clip()
        context.setFillColor(CGColor(gray: 0.12, alpha: 1))
        context.fill(CGRect(origin: .zero, size: size))
        var seed: UInt64 = 0x5EED
        for _ in 0..<900 {
            seed = seed &* 6364136223846793005 &+ 1442695040888963407
            let angle = from + (to - from) * CGFloat(seed >> 40 & 0xFFFF) / 0xFFFF
            let distance = radius * CGFloat(seed >> 20 & 0xFFFF) / 0xFFFF
            let bright = 0.25 + 0.5 * CGFloat(seed & 0xFF) / 0xFF
            context.setFillColor(CGColor(gray: bright, alpha: 1))
            let point = CGPoint(x: apex.x + cos(angle) * distance, y: apex.y + sin(angle) * distance)
            context.fillEllipse(in: CGRect(x: point.x, y: point.y, width: 3 * scale, height: 1.5 * scale))
        }
        context.setFillColor(CGColor(gray: 0.85, alpha: 1))
        context.fillEllipse(in: CGRect(x: apex.x - 18 * scale, y: apex.y - radius * 0.62, width: 36 * scale, height: 22 * scale))
        let sweep = from + (to - from) * CGFloat(seconds.truncatingRemainder(dividingBy: 2) / 2)
        context.setStrokeColor(CGColor(red: 0.35, green: 0.95, blue: 0.75, alpha: 0.9))
        context.setLineWidth(3 * scale)
        context.move(to: apex)
        context.addLine(to: CGPoint(x: apex.x + cos(sweep) * radius, y: apex.y + sin(sweep) * radius))
        context.strokePath()
        context.restoreGState()

        let label = String(format: "7.5 MHz   %.1f s", seconds)
        draw(label, size: 16 * scale, color: CGColor(gray: 0.9, alpha: 1), at: CGPoint(x: 16 * scale, y: 16 * scale), in: context)
    }

    /// A one-page PDF with a title, a few lines and a plotted curve.
    static func writePDF(title: String, lines: [String], to url: URL) throws {
        var box = CGRect(x: 0, y: 0, width: 612, height: 792)
        guard let consumer = CGDataConsumer(url: url as CFURL),
              let context = CGContext(consumer: consumer, mediaBox: &box, nil) else {
            throw CocoaError(.fileWriteUnknown, userInfo: [NSFilePathErrorKey: url.path])
        }
        context.beginPDFPage(nil)
        let ink = CGColor(gray: 0.1, alpha: 1)
        draw(title, size: 24, color: ink, at: CGPoint(x: 60, y: 720), in: context)
        for (index, line) in lines.enumerated() {
            draw(line, size: 13, color: ink, at: CGPoint(x: 60, y: 680 - CGFloat(index) * 22), in: context)
        }
        let plot = CGRect(x: 60, y: 260, width: 492, height: 300)
        context.setStrokeColor(CGColor(gray: 0.6, alpha: 1))
        context.setLineWidth(1)
        context.stroke(plot)
        context.setStrokeColor(CGColor(red: 0.1, green: 0.45, blue: 0.85, alpha: 1))
        context.setLineWidth(2)
        for step in 0...200 {
            let x = plot.minX + CGFloat(step) / 200 * plot.width
            let t = Double(step) / 200 * .pi * 6
            let y = plot.midY + CGFloat(sin(t) * exp(-Double(step) / 120)) * plot.height * 0.42
            step == 0 ? context.move(to: CGPoint(x: x, y: y)) : context.addLine(to: CGPoint(x: x, y: y))
        }
        context.strokePath()
        context.endPDFPage()
        context.closePDF()
    }

    static func draw(_ text: String, size: CGFloat, color: CGColor, at point: CGPoint, in context: CGContext,
                     font name: String = "Helvetica") {
        let font = CTFontCreateWithName(name as CFString, size, nil)
        let attributes: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: color]
        let line = CTLineCreateWithAttributedString(NSAttributedString(string: text, attributes: attributes))
        context.textPosition = point
        CTLineDraw(line, context)
    }
}
