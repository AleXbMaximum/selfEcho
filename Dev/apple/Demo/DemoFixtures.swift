import CoreGraphics
import CoreText
import Foundation
import ImageIO
import SelfEchoCore
import SelfEchoKit
import UniformTypeIdentifiers

/// The group the demo shows: close to the approved design, with enough history to page back.
enum DemoFixtures {
    static let mac = "d-mac"
    static let pc = "d-pc"
    static let phone = "d-phone"
    static let whiteboardText = "阵元 128\npitch 0.2 mm\nf0 = 7.5 MHz\n周五前重测 20 mm"

    static func devices(alone: Bool, now: Int64) -> [Device] {
        let this = Device(id: mac, name: "MacBook Pro", platform: .mac, isThis: true, online: true, behind: 0, lastSeenMs: nil)
        guard !alone else { return [this] }
        return [
            this,
            Device(id: pc, name: "Windows PC", platform: .windows, isThis: false, online: true, behind: 0, lastSeenMs: now),
            Device(id: phone, name: "iPhone", platform: .iphone, isThis: false, online: false, behind: 2,
                   lastSeenMs: now - 50 * 60_000),
        ]
    }

    static func messages(now: Int64, folder: String, scratch: URL) -> [Message] {
        let minute: Int64 = 60_000
        let day = 24 * 60 * minute
        var list: [Message] = []
        let names = [pc: "Windows PC", phone: "iPhone", mac: "MacBook Pro"]

        func add(_ id: String, _ from: String, _ at: Int64, _ content: Content, kept: Bool = false, waiting: [String] = []) {
            list.append(Message(id: id, from: from, fromName: names[from]!, to: nil, isMine: from == mac, atMs: at,
                                content: content, kept: kept, waitingFor: waiting))
        }

        let history = [
            (pc, "Sweep at 5 MHz is done, starting 7.5 next."),
            (mac, "Keep the same gain, please."),
            (phone, "Photos of the probe holder coming."),
            (pc, "Aperture is 128 elements, pitch 0.2 mm."),
            (mac, "Then f-number 2 is fine for 20 mm."),
            (pc, "Agreed."),
        ]
        let start = now - 2 * day
        for index in 0..<84 {
            let (from, text) = history[index % history.count]
            add("old-\(index)", from, start + Int64(index) * 9 * minute, .text(text: text))
        }

        for (index, plot) in ["Beam profile", "Phantom B-mode", "Probe holder", "Element map"].enumerated() {
            let image = plotImage(title: plot, seed: index)
            let path = write(image, named: "\(plot.replacingOccurrences(of: " ", with: "_")).png", in: scratch)
            add("img-\(index)", index % 2 == 0 ? phone : pc, now - day + Int64(index) * 30 * minute,
                .file(file: card(hash: "h-img-\(index)", name: path.lastPathComponent, size: 2_400_000 + UInt64(index) * 310_000,
                                 image: try? preview(of: image), here: .yes(path: path.path), holders: [pc, phone])))
        }

        add("raw", pc, now - day + 5 * 60 * minute,
            .file(file: card(hash: "h-raw", name: "raw_rf_2026-11-02.zip", size: 4_800_000_000, image: nil,
                             here: .cleaned(atMs: now - 14 * day), holders: [pc])))
        add("fig2", mac, now - 50 * minute,
            .file(file: card(hash: "h-fig2", name: "Fig2_axes_mm.pdf", size: 1_400_000, image: nil,
                             here: .yes(path: "\(folder)/Fig2_axes_mm.pdf"), holders: [pc, phone], kind: .pdf)),
            kept: true)
        add("sweep", pc, now - 7 * minute,
            .file(file: card(hash: "h-sweep", name: "sweep_7p5MHz.mat", size: 312_000_000, image: nil,
                             here: .arriving(done: 218_000_000), holders: [pc])))

        let whiteboard = whiteboardImage()
        let boardPath = write(whiteboard, named: "IMG_0412.jpg", in: scratch)
        let boardInfo = (try? preview(of: whiteboard)).map {
            ImageInfo(width: $0.width, height: $0.height, preview: $0.bytes, text: whiteboardText)
        }
        add("board", phone, now - 4 * minute,
            .file(file: FileCard(hash: "h-board", name: "IMG_0412.jpg", size: 2_900_000, kind: .image,
                                 image: boardInfo, video: nil, here: .yes(path: boardPath.path),
                                 holders: [pc, phone], canGet: true)))
        add("mm", mac, now - 3 * minute, .text(text: "图 2 坐标轴改成 mm，探头参数按白板上的来"), waiting: [phone])
        add("reply", pc, now - 1 * minute, .text(text: "收到，重测脚本在这里：D:\\sim\\retest_20mm.m"))
        return list
    }

    static func card(hash: String, name: String, size: UInt64, image: ImagePreview?, here: Here, holders: [String],
                     kind: FileKind? = nil) -> FileCard {
        FileCard(hash: hash, name: name, size: size, kind: kind ?? (image == nil ? .other : .image),
                 image: image.map { ImageInfo(width: $0.width, height: $0.height, preview: $0.bytes, text: nil) },
                 video: nil, here: here, holders: holders, canGet: holders.contains(pc))
    }

    static func preview(of image: CGImage) throws -> ImagePreview? {
        try ImagePreviewMaker.preview(ofData: encode(image, as: .png))
    }

    static func encode(_ image: CGImage, as type: UTType) -> Data {
        let data = NSMutableData()
        let destination = CGImageDestinationCreateWithData(data, type.identifier as CFString, 1, nil)!
        CGImageDestinationAddImage(destination, image, nil)
        CGImageDestinationFinalize(destination)
        return data as Data
    }

    static func write(_ image: CGImage, named name: String, in folder: URL) -> URL {
        let url = folder.appending(path: name)
        let type: UTType = url.pathExtension == "jpg" ? .jpeg : .png
        try? encode(image, as: type).write(to: url)
        return url
    }

    private static func context(width: Int, height: Int) -> CGContext {
        CGContext(data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
                  space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)!
    }

    private static func draw(_ text: String, size: CGFloat, color: CGColor, at point: CGPoint, in context: CGContext) {
        let font = CTFontCreateWithName("Noteworthy-Bold" as CFString, size, nil)
        let attributes: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: color]
        let line = CTLineCreateWithAttributedString(NSAttributedString(string: text, attributes: attributes))
        context.textPosition = point
        CTLineDraw(line, context)
    }

    /// A whiteboard with a probe sketch and four lines of notes, as in the design.
    static func whiteboardImage() -> CGImage {
        let width = 1600, height = 1000
        let context = context(width: width, height: height)
        let blue = CGColor(red: 0.16, green: 0.25, blue: 0.56, alpha: 1)
        let red = CGColor(red: 0.72, green: 0.16, blue: 0.16, alpha: 1)
        context.setFillColor(CGColor(gray: 0.86, alpha: 1))
        context.fill(CGRect(x: 0, y: 0, width: width, height: height))
        context.setFillColor(CGColor(gray: 0.97, alpha: 1))
        context.fill(CGRect(x: 40, y: 40, width: width - 80, height: height - 80))
        context.setStrokeColor(CGColor(gray: 0.72, alpha: 1))
        context.setLineWidth(10)
        context.stroke(CGRect(x: 40, y: 40, width: width - 80, height: height - 80))

        context.setStrokeColor(blue)
        context.setLineWidth(6)
        context.stroke(CGRect(x: 150, y: 640, width: 380, height: 90))
        for index in 1..<14 {
            let x = 150 + CGFloat(index) * 380 / 14
            context.move(to: CGPoint(x: x, y: 640))
            context.addLine(to: CGPoint(x: x, y: 730))
        }
        context.move(to: CGPoint(x: 160, y: 600))
        context.addQuadCurve(to: CGPoint(x: 340, y: 160), control: CGPoint(x: 230, y: 330))
        context.move(to: CGPoint(x: 520, y: 600))
        context.addQuadCurve(to: CGPoint(x: 340, y: 160), control: CGPoint(x: 450, y: 330))
        context.strokePath()
        context.setLineDash(phase: 0, lengths: [14, 12])
        context.move(to: CGPoint(x: 340, y: 600))
        context.addLine(to: CGPoint(x: 340, y: 260))
        context.strokePath()
        context.setLineDash(phase: 0, lengths: [])
        context.setStrokeColor(red)
        context.move(to: CGPoint(x: 150, y: 790))
        context.addLine(to: CGPoint(x: 530, y: 790))
        context.strokePath()
        draw("25.6 mm", size: 44, color: red, at: CGPoint(x: 250, y: 810), in: context)

        let lines = whiteboardText.split(separator: "\n").map(String.init)
        for (index, line) in lines.enumerated() {
            draw(line, size: 72, color: index == 3 ? red : blue, at: CGPoint(x: 700, y: 760 - CGFloat(index) * 150), in: context)
        }
        context.setStrokeColor(red)
        context.move(to: CGPoint(x: 700, y: 290))
        context.addQuadCurve(to: CGPoint(x: 1300, y: 290), control: CGPoint(x: 1000, y: 260))
        context.strokePath()
        return context.makeImage()!
    }

    /// A plotted curve, so the image grid has more than one picture.
    static func plotImage(title: String, seed: Int) -> CGImage {
        let width = 1200, height = 800
        let context = context(width: width, height: height)
        context.setFillColor(CGColor(gray: 0.98, alpha: 1))
        context.fill(CGRect(x: 0, y: 0, width: width, height: height))
        let hue = [CGColor(red: 0.1, green: 0.45, blue: 0.85, alpha: 1), CGColor(red: 0.85, green: 0.35, blue: 0.1, alpha: 1),
                   CGColor(red: 0.2, green: 0.6, blue: 0.35, alpha: 1), CGColor(red: 0.55, green: 0.3, blue: 0.75, alpha: 1)][seed % 4]
        context.setStrokeColor(CGColor(gray: 0.8, alpha: 1))
        context.setLineWidth(2)
        for index in 0...8 {
            let y = 100 + CGFloat(index) * 75
            context.move(to: CGPoint(x: 100, y: y))
            context.addLine(to: CGPoint(x: 1100, y: y))
        }
        context.strokePath()
        context.setStrokeColor(hue)
        context.setLineWidth(6)
        for step in 0...200 {
            let x = 100 + CGFloat(step) * 5
            let t = Double(step) / 200 * Double.pi * Double(4 + seed)
            let y = 400 + CGFloat(sin(t) * exp(-Double(step) / 140) * 260)
            step == 0 ? context.move(to: CGPoint(x: x, y: y)) : context.addLine(to: CGPoint(x: x, y: y))
        }
        context.strokePath()
        draw(title, size: 48, color: CGColor(gray: 0.2, alpha: 1), at: CGPoint(x: 100, y: 720), in: context)
        return context.makeImage()!
    }
}
