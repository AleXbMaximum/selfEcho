import CoreGraphics
import Foundation
import ImageIO
import SelfEchoCore
import Vision

/// An image to read text from.
public enum OCRSource: Sendable {
    /// A capture, already upright.
    case image(CGImage)
    /// The bytes of an image file, such as a paste.
    case data(Data)
    case file(URL)
}

public enum OCRError: LocalizedError, Equatable {
    case unreadableImage

    public var errorDescription: String? {
        "selfEcho could not open this image to find text in it."
    }
}

/// Runs 100% on-device OCR using macOS 26 Vision `RecognizeDocumentsRequest` (for native titles,
/// paragraphs, lists, and tables) with `RecognizeTextRequest` fallback only when document OCR finds
/// no text. The core words what Vision found as plain text and Markdown.
public enum VisionRecognizer {
    /// With English first, Vision can read the Latin part of a mixed line and drop its Chinese.
    /// Keep automatic detection for other scripts, with both forms of Chinese ahead of English.
    static func languages(supported: [Locale.Language]) -> [Locale.Language] {
        ["zh-Hans", "zh-Hant", "en-US"].compactMap { tag in
            let wanted = Locale.Language(identifier: tag)
            return supported.first { $0.minimalIdentifier == wanted.minimalIdentifier }
        }
    }

    /// Vision's time grows with the pixels it reads: a whole 5K capture took about 12 seconds.
    /// Larger images are read scaled down to this many pixels, which still leaves 11-point text
    /// on a 6K display at 2x some 16 pixels tall.
    static let maxPixels = 8_000_000

    /// `nil` when the image has no text.
    @concurrent
    public static func recognize(_ source: OCRSource) async throws -> OcrDocument? {
        let image = try readable(source)
        if let found = try await readDocument(image), let document = format(found) {
            return document
        }
        try Task.checkCancellation()
        return try await format(readLines(image))
    }

    /// The size an image is read at: its own, or the same shape scaled down to `maxPixels`.
    static func readingSize(width: Int, height: Int) -> (width: Int, height: Int) {
        let pixels = Double(width) * Double(height)
        guard pixels > Double(maxPixels) else { return (width, height) }
        let ratio = (Double(maxPixels) / pixels).squareRoot()
        return (max(1, Int((Double(width) * ratio).rounded(.down))), max(1, Int((Double(height) * ratio).rounded(.down))))
    }

    private static func readable(_ source: OCRSource) throws -> CGImage {
        switch source {
        case .image(let image):
            return try scaled(image)
        case .data(let data):
            return try decoded(CGImageSourceCreateWithData(data as CFData, nil))
        case .file(let url):
            return try decoded(CGImageSourceCreateWithURL(url as CFURL, nil))
        }
    }

    /// Decodes straight at the reading size, turned upright by its EXIF orientation, so a large
    /// photo is never decoded whole and a phone picture is not read on its side.
    private static func decoded(_ source: CGImageSource?) throws -> CGImage {
        guard let source, CGImageSourceGetCount(source) > 0,
              let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
              let width = properties[kCGImagePropertyPixelWidth] as? Int,
              let height = properties[kCGImagePropertyPixelHeight] as? Int,
              width > 0, height > 0
        else { throw OCRError.unreadableImage }
        let size = readingSize(width: width, height: height)
        let options = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceThumbnailMaxPixelSize: max(size.width, size.height),
            kCGImageSourceShouldCacheImmediately: true,
        ] as CFDictionary
        guard let image = CGImageSourceCreateThumbnailAtIndex(source, 0, options) else {
            throw OCRError.unreadableImage
        }
        return image
    }

    private static func scaled(_ image: CGImage) throws -> CGImage {
        let size = readingSize(width: image.width, height: image.height)
        guard size.width != image.width || size.height != image.height else { return image }
        guard let space = CGColorSpace(name: CGColorSpace.sRGB),
              let context = CGContext(
                  data: nil, width: size.width, height: size.height, bitsPerComponent: 8, bytesPerRow: 0,
                  space: space, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue
              )
        else { throw OCRError.unreadableImage }
        context.interpolationQuality = .medium
        context.draw(image, in: CGRect(x: 0, y: 0, width: size.width, height: size.height))
        guard let result = context.makeImage() else { throw OCRError.unreadableImage }
        return result
    }

    /// `nil` when the core finds no text in what Vision read.
    static func format(_ found: OcrInput) -> OcrDocument? {
        let document = readOcr(input: found)
        return document.text.isEmpty && document.markdown.isEmpty ? nil : document
    }

    /// Vision measures in fractions of the image from its bottom-left; the core reads pixels of
    /// the image Vision read, from its top-left.
    static func pixelBox(_ rect: CGRect, width: Int, height: Int) -> OcrBox {
        let (width, height) = (Double(width), Double(height))
        return OcrBox(
            x: Float(rect.minX * width), y: Float((1 - rect.maxY) * height),
            width: Float(rect.width * width), height: Float(rect.height * height)
        )
    }

    /// A block and where its top-left corner is, in Vision's fractions from the bottom-left.
    struct PlacedBlock {
        let top: Double
        let left: Double
        let block: OcrBlock
    }

    /// Blocks whose tops are this close, as a fraction of the image's height, share a row.
    static let rowTolerance = 0.015

    /// Top to bottom, and left to right within a row. A row is the blocks within
    /// `rowTolerance` of its highest one, so the order holds however the blocks are given.
    static func readingOrder(_ blocks: [PlacedBlock]) -> [OcrBlock] {
        var rows: [[PlacedBlock]] = []
        for block in blocks.sorted(by: { $0.top > $1.top }) {
            if let highest = rows.last?.first, highest.top - block.top <= rowTolerance {
                rows[rows.count - 1].append(block)
            } else {
                rows.append([block])
            }
        }
        return rows.flatMap { $0.sorted { $0.left < $1.left } }.map(\.block)
    }

    /// `nil` when Vision finds no document in the image. The blocks Vision found when it saw a
    /// title, list or table; otherwise the lines, whose layout the core works out, since
    /// `RecognizeDocumentsRequest` flattens code and headings into paragraphs.
    private static func readDocument(_ image: CGImage) async throws -> OcrInput? {
        var request = RecognizeDocumentsRequest()
        request.textRecognitionOptions.recognitionLanguages = languages(supported: request.supportedRecognitionLanguages)
        request.textRecognitionOptions.automaticallyDetectLanguage = true
        request.textRecognitionOptions.useLanguageCorrection = true
        request.barcodeDetectionOptions.enabled = false
        let observations = try await request.perform(on: image)
        guard !observations.isEmpty else { return nil }

        var placed: [PlacedBlock] = []
        var occupied: [CGRect] = []
        func place(_ block: OcrBlock, at rect: CGRect, occupying: Bool) {
            placed.append(PlacedBlock(top: rect.maxY, left: rect.minX, block: block))
            if occupying { occupied.append(rect) }
        }

        for observation in observations {
            let document = observation.document
            if let title = document.title {
                let text = title.transcript.trimmingCharacters(in: .whitespacesAndNewlines)
                if !text.isEmpty { place(.title(text: text), at: title.boundingRegion.boundingBox.cgRect, occupying: true) }
            }
            for table in document.tables {
                let rows = table.rows.map { row in row.map { cell in cell.content.text.transcript } }
                if !rows.isEmpty { place(.table(rows: rows), at: table.boundingRegion.boundingBox.cgRect, occupying: true) }
            }
            for list in document.lists {
                let items = list.items.map { item -> OcrListItem in
                    let ordered: Bool = switch item.markerType {
                    case .decimal, .decorativeDecimal, .compositeDecimal, .lowercaseLatin, .uppercaseLatin: true
                    case .bullet, .hyphen, nil: false
                    @unknown default: false
                    }
                    let body = item.itemString.isEmpty ? item.content.text.transcript : item.itemString
                    return OcrListItem(depth: 0, ordered: ordered, marker: item.markerString, text: body)
                }
                if !items.isEmpty { place(.list(items: items), at: list.boundingRegion.boundingBox.cgRect, occupying: true) }
            }
            for paragraph in document.paragraphs {
                let rect = paragraph.boundingRegion.boundingBox.cgRect
                // Vision can group a title and the following Chinese body line in one paragraph.
                // The paragraph's center then belongs to neither line. Check each line instead.
                if occupied.contains(where: { $0.intersects(rect) }), !paragraph.lines.isEmpty {
                    for line in paragraph.lines {
                        let bounds = line.boundingBox.cgRect
                        let center = CGPoint(x: bounds.midX, y: bounds.midY)
                        if occupied.contains(where: { $0.contains(center) }) { continue }
                        guard let text = line.topCandidates(1).first?.string else { continue }
                        place(.paragraph(text: text), at: bounds, occupying: false)
                    }
                    continue
                }
                let text = paragraph.transcript.trimmingCharacters(in: .whitespacesAndNewlines)
                if !text.isEmpty { place(.paragraph(text: text), at: rect, occupying: false) }
            }
        }

        guard occupied.isEmpty else { return .blocks(blocks: readingOrder(placed)) }
        let lines = observations.flatMap(\.document.text.lines)
        return .lines(lines: lines.compactMap { line(of: $0, in: image) })
    }

    private static func readLines(_ image: CGImage) async throws -> OcrInput {
        var request = RecognizeTextRequest()
        request.recognitionLevel = .accurate
        request.recognitionLanguages = languages(supported: request.supportedRecognitionLanguages)
        request.automaticallyDetectsLanguage = true
        let observations = try await request.perform(on: image)
        return .lines(lines: observations.compactMap { line(of: $0, in: image) })
    }

    /// A line with the box of each word, or with none when Vision cannot place one of them, since
    /// the core then reads the words in place of the line's text.
    private static func line(of observation: RecognizedTextObservation, in image: CGImage) -> OcrLine? {
        guard let top = observation.topCandidates(1).first else { return nil }
        let box = { (rect: CGRect) in pixelBox(rect, width: image.width, height: image.height) }
        var words: [OcrWord] = []
        for word in top.string.split(whereSeparator: \.isWhitespace) {
            guard let placed = top.boundingBox(for: word.startIndex..<word.endIndex) else {
                words = []
                break
            }
            words.append(OcrWord(text: String(word), bounds: box(placed.boundingBox.cgRect)))
        }
        return OcrLine(text: top.string, bounds: box(observation.boundingBox.cgRect), words: words)
    }
}
