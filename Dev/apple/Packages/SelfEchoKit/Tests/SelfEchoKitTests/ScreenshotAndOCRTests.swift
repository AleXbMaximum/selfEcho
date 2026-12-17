import CoreGraphics
import Foundation
import Testing
@testable import SelfEchoKit

@Suite("Shortcuts, Screenshot Encoding and Markdown OCR")
struct ScreenshotAndOCRTests {
    #if os(macOS)
    @Test("Shortcut preferences validate, format and round-trip")
    func shortcutPreferencesRoundTrip() throws {
        let defaults = ShortcutPreferences.defaults
        #expect(defaults.toggleWindow?.displayString == "⌥⌘L")
        #expect(defaults.captureScreenshot?.displayString == "⌥⌘A")
        #expect(defaults.captureScreenshot?.spokenName == "Option+Command+A")

        let data = try PropertyListEncoder().encode(defaults)
        let decoded = try PropertyListDecoder().decode(ShortcutPreferences.self, from: data)
        #expect(try decoded.validated() == defaults)

        let invalid = ShortcutKey(keyCode: 0, modifiers: ShortcutKey.shiftMask)
        #expect(!invalid.isValid)
        let modifierOnly = ShortcutKey(keyCode: 55, modifiers: ShortcutKey.cmdMask)
        #expect(!modifierOnly.isValid)
    }
    #endif

    @Test("Screenshot encoder honors Retina native vs 1x logical scale and PNG/JPEG quality")
    func screenshotEncoderQualityAndScale() throws {
        let image = makeTestImage(width: 400, height: 240)

        var lossless = ScreenshotSettings(scale: .native, preset: .lossless)
        let png = try ScreenshotEncoder.encode(image, backingScale: 2, settings: lossless)
        #expect(png.width == 400)
        #expect(png.height == 240)
        #expect(png.fileExtension == "png")
        #expect(png.data.starts(with: [0x89, 0x50, 0x4E, 0x47]))
        #expect(lossless.shortLabel(backingScale: 2) == "PNG · 2x")

        lossless.scale = .logical1x
        let half = try ScreenshotEncoder.encode(image, backingScale: 2, settings: lossless)
        #expect(half.width == 200)
        #expect(half.height == 120)
        #expect(lossless.shortLabel(backingScale: 2) == "PNG · 1x")

        var high = ScreenshotSettings(scale: .native, preset: .high)
        let jpgHigh = try ScreenshotEncoder.encode(image, backingScale: 2, settings: high)
        high.applyPreset(.compact)
        let jpgCompact = try ScreenshotEncoder.encode(image, backingScale: 2, settings: high)
        #expect(jpgHigh.fileExtension == "jpg")
        #expect(jpgHigh.data.starts(with: [0xFF, 0xD8, 0xFF]))
        #expect(jpgCompact.data.count <= jpgHigh.data.count)
    }

    @Test("DocumentMarkdownFormatter emits headings, lists, escaped GFM tables, and code blocks")
    func markdownFormatting() {
        let structured = DocumentMarkdownFormatter.format(blocks: [
            .title("Probe Calibration"),
            .paragraph("Run zero-offset check."),
            .list([
                OCRListItem(ordered: false, marker: "•", text: "Temp 23.5 C"),
                OCRListItem(ordered: true, marker: "1)", text: "Gain +12 dB"),
            ]),
            .table([
                ["Channel", "Status"],
                ["CH-01", "PASS | OK"],
            ]),
        ])
        #expect(structured?.markdown == """
        # Probe Calibration

        Run zero-offset check.

        - Temp 23.5 C
        1. Gain +12 dB

        | Channel | Status |
        | --- | --- |
        | CH-01 | PASS \\| OK |
        """)

        let code = DocumentMarkdownFormatter.format(lines: [
            OCRPositionedLine(text: "pub fn run() -> Result<()> {", x: 0.1, y: 0.1, width: 0.5, height: 0.04),
            OCRPositionedLine(text: "let x = 1;", x: 0.16, y: 0.16, width: 0.2, height: 0.04),
            OCRPositionedLine(text: "}", x: 0.1, y: 0.22, width: 0.05, height: 0.04),
        ])
        #expect(code?.markdown.hasPrefix("```\npub fn run()") == true)
        #expect(code?.markdown.hasSuffix("\n```") == true)
    }

    private func makeTestImage(width: Int, height: Int) -> CGImage {
        let space = CGColorSpaceCreateDeviceRGB()
        let ctx = CGContext(
            data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
            space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
        )!
        for y in stride(from: 0, to: height, by: 8) {
            for x in stride(from: 0, to: width, by: 8) {
                ctx.setFillColor(
                    red: CGFloat((x * 13 + y * 7) % 255) / 255.0,
                    green: CGFloat((x * 5 + y * 17) % 255) / 255.0,
                    blue: CGFloat((x * 19 + y * 3) % 255) / 255.0,
                    alpha: 1
                )
                ctx.fill(CGRect(x: x, y: y, width: 8, height: 8))
            }
        }
        return ctx.makeImage()!
    }
}
