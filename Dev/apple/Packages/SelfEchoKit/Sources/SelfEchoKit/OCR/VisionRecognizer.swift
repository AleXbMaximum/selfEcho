import CoreGraphics
import Foundation
import ImageIO
import Vision

/// Runs 100% on-device OCR using macOS 26 Vision `RecognizeDocumentsRequest` (for native titles,
/// paragraphs, lists, and tables) with `RecognizeTextRequest` fallback only when document OCR finds
/// no text.
public enum VisionRecognizer {
    /// Downscaling huge 2x/3x Retina captures before Vision cuts latency from ~12s to ~1–2s
    /// without affecting the full-resolution screenshot file that is sent or copied.
    private static let maxOCRSide = 1600

    public static func recognize(cgImage: CGImage) async throws -> OCRResult? {
        let prepared = downscaleForOCR(cgImage)
        if let structured = try await recognizeDocument(cgImage: prepared) {
            return structured
        }
        return try await recognizeLines(cgImage: prepared)
    }

    private static func downscaleForOCR(_ image: CGImage) -> CGImage {
        let longest = max(image.width, image.height)
        guard longest > maxOCRSide else { return image }
        let ratio = CGFloat(maxOCRSide) / CGFloat(longest)
        let w = max(1, Int((CGFloat(image.width) * ratio).rounded()))
        let h = max(1, Int((CGFloat(image.height) * ratio).rounded()))
        guard let space = CGColorSpace(name: CGColorSpace.sRGB),
              let ctx = CGContext(
                  data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0,
                  space: space, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue
              )
        else { return image }
        ctx.interpolationQuality = .medium
        ctx.draw(image, in: CGRect(x: 0, y: 0, width: w, height: h))
        return ctx.makeImage() ?? image
    }

    public static func recognize(data: Data) async throws -> OCRResult? {
        guard let source = CGImageSourceCreateWithData(data as CFData, nil),
              let image = CGImageSourceCreateImageAtIndex(source, 0, nil)
        else {
            return nil
        }
        return try await recognize(cgImage: image)
    }

    public static func recognize(fileAt url: URL) async throws -> OCRResult? {
        guard let source = CGImageSourceCreateWithURL(url as CFURL, nil),
              let image = CGImageSourceCreateImageAtIndex(source, 0, nil)
        else {
            return nil
        }
        return try await recognize(cgImage: image)
    }

    private static func recognizeDocument(cgImage: CGImage) async throws -> OCRResult? {
        var request = RecognizeDocumentsRequest()
        request.textRecognitionOptions.automaticallyDetectLanguage = true
        request.textRecognitionOptions.useLanguageCorrection = true
        request.barcodeDetectionOptions.enabled = false
        let observations = try await request.perform(on: cgImage)
        guard !observations.isEmpty else { return nil }

        // Collect structured blocks sorted top-to-bottom (Vision coordinates have origin at bottom-left,
        // so larger maxY is higher on screen).
        struct PlacedBlock {
            let topY: Double
            let leftX: Double
            let block: OCRDocumentBlock
        }

        var placed: [PlacedBlock] = []
        var occupiedRegions: [CGRect] = []
        var hasStructuredContainer = false

        for observation in observations {
            let doc = observation.document
            if let title = doc.title {
                let rect = title.boundingRegion.boundingBox.cgRect
                let text = title.transcript.trimmingCharacters(in: .whitespacesAndNewlines)
                if !text.isEmpty {
                    placed.append(PlacedBlock(topY: rect.maxY, leftX: rect.minX, block: .title(text)))
                    occupiedRegions.append(rect)
                    hasStructuredContainer = true
                }
            }
            for table in doc.tables {
                let rect = table.boundingRegion.boundingBox.cgRect
                let grid = table.rows.map { row in
                    row.map { cell in cell.content.text.transcript }
                }
                if !grid.isEmpty {
                    placed.append(PlacedBlock(topY: rect.maxY, leftX: rect.minX, block: .table(grid)))
                    occupiedRegions.append(rect)
                    hasStructuredContainer = true
                }
            }
            for list in doc.lists {
                let rect = list.boundingRegion.boundingBox.cgRect
                let items = list.items.map { item -> OCRListItem in
                    let ordered: Bool = switch item.markerType {
                    case .decimal, .decorativeDecimal, .compositeDecimal, .lowercaseLatin, .uppercaseLatin: true
                    case .bullet, .hyphen, nil: false
                    @unknown default: false
                    }
                    let body = item.itemString.isEmpty ? item.content.text.transcript : item.itemString
                    return OCRListItem(ordered: ordered, marker: item.markerString, text: body)
                }
                if !items.isEmpty {
                    placed.append(PlacedBlock(topY: rect.maxY, leftX: rect.minX, block: .list(items)))
                    occupiedRegions.append(rect)
                    hasStructuredContainer = true
                }
            }
            for paragraph in doc.paragraphs {
                let rect = paragraph.boundingRegion.boundingBox.cgRect
                // Skip paragraphs whose center falls inside a table, list, or title already emitted.
                let center = CGPoint(x: rect.midX, y: rect.midY)
                if occupiedRegions.contains(where: { $0.contains(center) }) { continue }
                let text = paragraph.transcript.trimmingCharacters(in: .whitespacesAndNewlines)
                if !text.isEmpty {
                    placed.append(PlacedBlock(topY: rect.maxY, leftX: rect.minX, block: .paragraph(text)))
                }
            }
        }

        // If Vision found no title/table/list structure, inspect the lines `RecognizeDocumentsRequest`
        // already recognized instead of running a second full Vision pass.
        if !hasStructuredContainer {
            let docLines: [OCRPositionedLine] = observations.flatMap { obs in
                obs.document.text.lines.compactMap { line -> OCRPositionedLine? in
                    guard let top = line.topCandidates(1).first else { return nil }
                    let box = line.boundingBox.cgRect
                    return OCRPositionedLine(
                        text: top.string,
                        x: box.minX,
                        y: 1.0 - box.maxY,
                        width: box.width,
                        height: box.height
                    )
                }
            }
            if let lineResult = DocumentMarkdownFormatter.format(lines: docLines),
               lineResult.markdown.hasPrefix("```") {
                return lineResult
            }
        }

        placed.sort { lhs, rhs in
            if abs(lhs.topY - rhs.topY) > 0.015 {
                return lhs.topY > rhs.topY
            }
            return lhs.leftX < rhs.leftX
        }
        return DocumentMarkdownFormatter.format(blocks: placed.map(\.block))
    }

    private static func recognizeLines(cgImage: CGImage) async throws -> OCRResult? {
        var request = RecognizeTextRequest()
        request.recognitionLevel = .accurate
        request.automaticallyDetectsLanguage = true
        let observations = try await request.perform(on: cgImage)
        guard !observations.isEmpty else { return nil }

        let lines: [OCRPositionedLine] = observations.compactMap { obs in
            guard let top = obs.topCandidates(1).first else { return nil }
            let box = obs.boundingBox.cgRect
            // Convert bottom-left normalized Vision coordinates into top-left coordinates.
            return OCRPositionedLine(
                text: top.string,
                x: box.minX,
                y: 1.0 - box.maxY,
                width: box.width,
                height: box.height
            )
        }
        return DocumentMarkdownFormatter.format(lines: lines)
    }
}
