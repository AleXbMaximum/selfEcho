import CoreGraphics
import Foundation
import SelfEchoCore
import Testing
@testable import SelfEchoKit

@Suite("Shortcuts, Screenshot Encoding and Markdown OCR")
struct ScreenshotAndOCRTests {
    #if os(macOS)
    @Test("Only combinations other apps do not use become global shortcuts")
    func shortcutCombinations() {
        let cmd = ShortcutKey.cmdMask, shift = ShortcutKey.shiftMask
        let option = ShortcutKey.optionMask, control = ShortcutKey.controlMask
        let cases: [(name: String, keyCode: UInt32, modifiers: UInt32, allowed: Bool)] = [
            ("⌘C", 8, cmd, false),
            ("⌘S", 1, cmd, false),
            ("⌘Q", 12, cmd, false),
            ("⌘Space", 49, cmd, false),
            ("⌘1", 18, cmd, false),
            ("⌘,", 43, cmd, false),
            ("A alone", 0, 0, false),
            ("⇧A", 0, shift, false),
            ("⌥⌘A", 0, option | cmd, true),
            ("⌃A", 0, control, true),
            ("⌥Space", 49, option, true),
            ("⇧⌘A", 0, shift | cmd, true),
            ("⌘F5", 96, cmd, true),
            ("F5 alone", 96, 0, false),
            ("⇧F5", 96, shift, false),
            ("⌥F12", 111, option, true),
            ("⌘ key alone", 55, cmd, false),
            ("an unknown key", 200, option, false),
        ]
        for item in cases {
            let key = ShortcutKey(keyCode: item.keyCode, modifiers: item.modifiers)
            #expect(key.isValid == item.allowed, "\(item.name)")
        }
    }

    @Test("Two actions never share a shortcut, and stored ones are checked again")
    func shortcutConflicts() throws {
        let defaults = ShortcutPreferences.defaults
        let toggle = try #require(defaults[.toggleWindow])
        let commandC = ShortcutKey(keyCode: 8, modifiers: ShortcutKey.cmdMask)
        let cases: [(name: String, action: ShortcutAction, key: ShortcutKey?, error: ShortcutError?)] = [
            ("taken by the other action", .captureScreenshot, toggle,
             ShortcutError(action: .captureScreenshot, reason: "Already used for Open or hide selfEcho.")),
            ("same key on the same action", .toggleWindow, toggle, nil),
            ("turned off", .captureScreenshot, nil, nil),
            ("not allowed", .toggleWindow, commandC,
             ShortcutError(action: .toggleWindow, reason: "Other apps use Command with this key. Add Option or Control.")),
        ]
        for item in cases {
            do throws(ShortcutError) {
                let next = try defaults.setting(item.action, to: item.key)
                #expect(item.error == nil, "\(item.name)")
                #expect(next[item.action] == item.key, "\(item.name)")
            } catch {
                #expect(error == item.error, "\(item.name)")
            }
        }

        let stored: [(name: String, preferences: ShortcutPreferences, valid: Bool)] = [
            ("defaults", defaults, true),
            ("both on one key", ShortcutPreferences(toggleWindow: toggle, captureScreenshot: toggle), false),
            ("Command alone, allowed by an older version",
             ShortcutPreferences(toggleWindow: commandC, captureScreenshot: nil), false),
        ]
        for item in stored {
            let data = try PropertyListEncoder().encode(item.preferences)
            let decoded = try PropertyListDecoder().decode(ShortcutPreferences.self, from: data)
            #expect(decoded == item.preferences, "\(item.name)")
            #expect(((try? decoded.validated()) != nil) == item.valid, "\(item.name)")
        }
    }
    #endif

    @Test("Settings saved by an older version keep every field they have")
    func olderScreenshotSettings() throws {
        func settings(_ edit: (inout ScreenshotSettings) throws -> Void) throws -> ScreenshotSettings {
            var settings = ScreenshotSettings()
            try edit(&settings)
            return settings
        }
        let cases: [(name: String, stored: [String: Any], expected: ScreenshotSettings?)] = try [
            ("before automatic OCR", ["scale": "logical1x", "preset": "custom", "jpegQuality": 70],
             settings { $0.scale = .logical1x; try $0.setCustomQuality(70) }),
            ("before pasted-image OCR",
             ["scale": "native", "preset": "high", "jpegQuality": 92, "autoOcrScreenshots": false],
             settings { try $0.applyPreset(.high); $0.autoOcrScreenshots = false }),
            ("nothing saved yet", [:], ScreenshotSettings()),
            ("a custom quality the core does not allow", ["preset": "custom", "jpegQuality": 10], nil),
            ("a preset this version does not know", ["preset": "ultra"], nil),
        ]
        for item in cases {
            let data = try PropertyListSerialization.data(fromPropertyList: item.stored, format: .binary, options: 0)
            let decoded = try? PropertyListDecoder().decode(ScreenshotSettings.self, from: data)
            #expect(decoded == item.expected, "\(item.name)")
            if let decoded {
                let again = try PropertyListDecoder().decode(ScreenshotSettings.self, from: PropertyListEncoder().encode(decoded))
                #expect(again == decoded, "\(item.name)")
            }
        }
    }

    @Test("Screenshot encoder honors Retina native vs 1x logical scale and PNG/JPEG quality")
    func screenshotEncoderQualityAndScale() async throws {
        let image = makeTestImage(width: 400, height: 240)

        var lossless = ScreenshotSettings()
        let png = try await ScreenshotEncoder.encode(image, backingScale: 2, settings: lossless)
        #expect(png.width == 400)
        #expect(png.height == 240)
        #expect(png.fileExtension == "png")
        #expect(png.data.starts(with: [0x89, 0x50, 0x4E, 0x47]))
        #expect(lossless.shortLabel(backingScale: 2) == "PNG · 2x")

        lossless.scale = .logical1x
        let half = try await ScreenshotEncoder.encode(image, backingScale: 2, settings: lossless)
        #expect(half.width == 200)
        #expect(half.height == 120)
        #expect(lossless.shortLabel(backingScale: 2) == "PNG · 1x")

        var high = ScreenshotSettings()
        try high.applyPreset(.high)
        let jpgHigh = try await ScreenshotEncoder.encode(image, backingScale: 2, settings: high)
        try high.applyPreset(.compact)
        let jpgCompact = try await ScreenshotEncoder.encode(image, backingScale: 2, settings: high)
        #expect(jpgHigh.fileExtension == "jpg")
        #expect(jpgHigh.data.starts(with: [0xFF, 0xD8, 0xFF]))
        #expect(jpgCompact.data.count <= jpgHigh.data.count)
    }

    @Test("Chinese precedes English only where Vision supports it")
    func ocrLanguages() {
        let cases = [
            (["en-US", "zh-Hant", "zh-Hans"], ["zh-Hans", "zh-Hant", "en-US"]),
            (["en-US", "zh-Hant"], ["zh-Hant", "en-US"]),
            (["en-US"], ["en-US"]),
        ]
        for (supported, expected) in cases {
            let languages = VisionRecognizer.languages(supported: supported.map(Locale.Language.init(identifier:)))
            #expect(languages == expected.map(Locale.Language.init(identifier:)))
        }
    }

    @Test("Large images are read for text at about 8 megapixels, never smaller")
    func ocrReadingSize() {
        let cases: [(name: String, width: Int, height: Int, read: (Int, Int))] = [
            ("a small selection", 1600, 900, (1600, 900)),
            ("just under the limit", 2828, 2828, (2828, 2828)),
            ("a whole 5K display at 2x", 5120, 2880, (3771, 2121)),
            ("a whole 6K display at 2x, still above its 1x size", 6016, 3384, (3771, 2121)),
            ("a 48-megapixel photo", 8064, 6048, (3265, 2449)),
            ("a long strip", 100, 200_000, (63, 126_491)),
        ]
        for item in cases {
            let size = VisionRecognizer.readingSize(width: item.width, height: item.height)
            #expect(size.width == item.read.0 && size.height == item.read.1, "\(item.name)")
        }
    }

    @Test("Blocks read top to bottom, and left to right within a row")
    func ocrReadingOrder() {
        func block(_ name: String, top: Double, left: Double) -> VisionRecognizer.PlacedBlock {
            VisionRecognizer.PlacedBlock(top: top, left: left, block: .paragraph(text: name))
        }
        let cases: [(name: String, blocks: [VisionRecognizer.PlacedBlock], order: [String])] = [
            ("two columns", [block("right", top: 0.9, left: 0.5), block("left", top: 0.905, left: 0.1)],
             ["left", "right"]),
            ("two rows", [block("lower", top: 0.5, left: 0.1), block("upper", top: 0.9, left: 0.6)],
             ["upper", "lower"]),
            ("a slope deeper than one row", [
                block("c", top: 0.88, left: 0.1), block("a", top: 0.9, left: 0.3), block("b", top: 0.89, left: 0.2),
            ], ["b", "a", "c"]),
        ]
        for item in cases {
            let order = VisionRecognizer.readingOrder(item.blocks).map { block -> String in
                guard case .paragraph(let name) = block else { return "" }
                return name
            }
            #expect(order == item.order, "\(item.name)")
        }
    }

    @Test("Vision's boxes reach the core in pixels of the image read, from its top-left")
    func ocrPixelBoxes() {
        let cases: [(name: String, rect: CGRect, image: (Int, Int), box: OcrBox)] = [
            ("the whole image", CGRect(x: 0, y: 0, width: 1, height: 1), (800, 600),
             OcrBox(x: 0, y: 0, width: 800, height: 600)),
            ("a line near the top", CGRect(x: 0.1, y: 0.8, width: 0.5, height: 0.05), (1000, 400),
             OcrBox(x: 100, y: 60, width: 500, height: 20)),
            ("a word at the bottom-right", CGRect(x: 0.75, y: 0, width: 0.25, height: 0.125), (3771, 2121),
             OcrBox(x: 2828.25, y: 1855.875, width: 942.75, height: 265.125)),
        ]
        for item in cases {
            let box = VisionRecognizer.pixelBox(item.rect, width: item.image.0, height: item.image.1)
            #expect(box == item.box, "\(item.name)")
        }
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
