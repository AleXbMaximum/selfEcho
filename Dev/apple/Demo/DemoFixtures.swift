import CoreGraphics
import CoreText
import Foundation
import ImageIO
import SelfEchoCore
import SelfEchoKit
import UniformTypeIdentifiers

/// The group the demo shows: this Mac, a PC and a phone, with direct messages both ways, every
/// kind of file in every state, and enough history to page back.
enum DemoFixtures {
    static let mac = "d-mac"
    static let pc = "d-pc"
    static let phone = "d-phone"
    static let names = [mac: "MacBook Pro", pc: "Lab PC", phone: "iPhone"]
    static let whiteboardText = "阵元 128\npitch 0.2 mm\nf0 = 7.5 MHz\n周五前重测 20 mm"

    static func devices(alone: Bool, now: Int64) -> [Device] {
        let this = Device(id: mac, name: names[mac]!, platform: .mac, isThis: true, online: true,
                          ip: "192.168.1.20", behind: 0, lastSeenMs: nil)
        guard !alone else { return [this] }
        return [
            this,
            Device(id: pc, name: names[pc]!, platform: .windows, isThis: false, online: true,
                   ip: "192.168.1.21", behind: 0, lastSeenMs: now),
            Device(id: phone, name: names[phone]!, platform: .iphone, isThis: false, online: false,
                   ip: "192.168.1.22", behind: 2, lastSeenMs: now - 50 * 60_000),
        ]
    }

    /// What the messages point at on this Mac, written into the demo's scratch folder.
    struct Files: Sendable {
        let folder: URL
        /// `nil` when AVFoundation could not read the video it wrote, which then goes as a plain file.
        let videoPreview: VideoPreview?
        let notHerePoster: ImagePreview?
        let plots: [(name: String, preview: ImagePreview?)]
        let whiteboard: ImagePreview?
        let licenseError: ImagePreview?

        func path(_ name: String) -> String {
            folder.appending(path: name).path
        }
    }

    static let videoName = "Beam sweep.mov"
    static let plotTitles = ["Beam profile", "Phantom B-mode", "Probe holder", "Element map"]

    static func files(in folder: URL) async -> Files {
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let plots = plotTitles.enumerated().map { index, title in
            let image = plotImage(title: title, seed: index)
            let name = "\(title.replacingOccurrences(of: " ", with: "_")).png"
            write(image, named: name, in: folder)
            return (name: name, preview: try? preview(of: image))
        }
        let whiteboard = whiteboardImage()
        write(whiteboard, named: "IMG_0412.jpg", in: folder)
        let license = plotImage(title: "License error 0x51", seed: 3)
        write(license, named: "license_error.png", in: folder)

        try? DemoMedia.writePDF(title: "Fig. 2  Lateral profile", lines: ["Axes in mm, f-number 2, 20 mm depth."],
                                to: folder.appending(path: "Fig2_axes_mm.pdf"))
        try? DemoMedia.writePDF(title: "Trip, December 18", lines: ["Flight 1:05 PM, seat 14A.", "Hotel near the lab."],
                                to: folder.appending(path: "Itinerary_Dec18.pdf"))
        try? DemoMedia.writePDF(title: "Notes, November 2", lines: ["Sweep at 5 MHz done."],
                                to: folder.appending(path: "notes_1102.pdf"))
        try? Data("depth_mm,amplitude\n10,0.82\n20,0.64\n30,0.41\n".utf8)
            .write(to: folder.appending(path: "calibration_2026-12.csv"))

        let video = folder.appending(path: videoName)
        var videoPreview: VideoPreview?
        do {
            try await DemoMedia.writeVideo(to: video)
            videoPreview = await VideoPreviewMaker.preview(ofFileAt: video)
        } catch {
            print("The demo could not write its video: \(error)")
        }
        let poster = DemoMedia.scanFrame(size: CGSize(width: 1280, height: 720), at: 0.7)
        return Files(folder: folder, videoPreview: videoPreview, notHerePoster: try? preview(of: poster),
                     plots: plots, whiteboard: try? preview(of: whiteboard), licenseError: try? preview(of: license))
    }

    static func messages(now: Int64, files: Files) -> [Message] {
        let minute: Int64 = 60_000
        let day = 24 * 60 * minute
        var list: [Message] = []

        func add(_ id: String, _ from: String, _ at: Int64, _ content: Content, to: String? = nil, kept: Bool = false,
                 waiting: [String] = []) {
            list.append(Message(
                id: id, from: from, fromName: names[from]!, to: to.map { Recipient(id: $0, name: names[$0]!) },
                isMine: from == mac, atMs: at, content: content, kept: kept, waitingFor: waiting
            ))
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

        for (index, plot) in files.plots.enumerated() {
            add("img-\(index)", index % 2 == 0 ? phone : pc, now - day + Int64(index) * 30 * minute,
                .file(file: card("h-img-\(index)", plot.name, 2_400_000 + UInt64(index) * 310_000,
                                 here: .yes(path: files.path(plot.name)), holders: [pc, phone], image: plot.preview)))
        }
        add("raw", pc, now - day + 5 * 60 * minute,
            .file(file: card("h-raw", "raw_rf_2026-11-02.zip", 4_800_000_000, here: .cleaned(atMs: now - 14 * day),
                             holders: [pc])))
        add("scan07", pc, now - day + 6 * 60 * minute,
            .file(file: card("h-scan07", "phantom_scan_07.mp4", 820_000_000, here: .notSaved, holders: [pc],
                             video: files.notHerePoster.map {
                                 VideoInfo(width: $0.width, height: $0.height, durationMs: 95_000, poster: $0.bytes)
                             })))
        add("notes", pc, now - day + 7 * 60 * minute,
            .file(file: card("r3", "notes_1102.pdf", 40_000_000, here: .removed(deletesAtMs: now + 6 * day),
                             holders: [pc, phone])))

        add("parking", phone, now - 120 * minute, .text(text: "Parked on level 2, spot B14."), to: mac)
        add("itinerary", mac, now - 90 * minute,
            .file(file: card("h-itinerary", "Itinerary_Dec18.pdf", 180_000, here: .yes(path: files.path("Itinerary_Dec18.pdf")),
                             holders: [])),
            to: phone, waiting: [phone])
        add("fig2", mac, now - 50 * minute,
            .file(file: card("h-fig2", "Fig2_axes_mm.pdf", 1_400_000, here: .yes(path: files.path("Fig2_axes_mm.pdf")),
                             holders: [pc, phone])),
            kept: true)
        add("calibration", pc, now - 45 * minute,
            .file(file: card("h-calibration", "calibration_2026-12.csv", 64_000,
                             here: .yes(path: files.path("calibration_2026-12.csv")), holders: [pc])))
        add("script", pc, now - 40 * minute,
            .file(file: card("h-script", "retest_20mm.m", 12_000, here: .gone, holders: [pc])))
        add("ask", mac, now - 30 * minute,
            .text(text: "Can you rerun the 20 mm case tonight? Only the lab machine has the license."), to: pc)
        add("answer", pc, now - 28 * minute, .text(text: "Will do. Results go to D:\\sim\\out by morning."), to: mac)
        add("license", pc, now - 27 * minute,
            .file(file: card("h-license", "license_error.png", 310_000, here: .yes(path: files.path("license_error.png")),
                             holders: [pc], image: files.licenseError)),
            to: mac)
        add("sweepVideo", phone, now - 20 * minute,
            .file(file: card("h-sweep-video", videoName, 2_100_000, here: .yes(path: files.path(videoName)),
                             holders: [phone], video: files.videoPreview.map {
                                 VideoInfo(width: $0.width, height: $0.height, durationMs: $0.durationMs, poster: $0.poster)
                             })))
        add("recording", phone, now - 12 * minute,
            .file(file: card("h-recording", "screen_recording.webm", 48_000_000, here: .waiting, holders: [phone])))
        add("sweep", pc, now - 7 * minute,
            .file(file: card("h-sweep", "sweep_7p5MHz.mat", 312_000_000, here: .arriving(done: 218_000_000), holders: [pc])))
        add("board", phone, now - 4 * minute,
            .file(file: card("h-board", "IMG_0412.jpg", 2_900_000, here: .yes(path: files.path("IMG_0412.jpg")),
                             holders: [pc, phone],
                             image: files.whiteboard, imageText: whiteboardText)))
        add("mm", mac, now - 3 * minute, .text(text: "图 2 坐标轴改成 mm，探头参数按白板上的来"), waiting: [phone])
        add("reply", pc, now - 1 * minute, .text(text: "收到，重测脚本在这里：D:\\sim\\retest_20mm.m"))
        return list
    }

    static func card(_ hash: String, _ name: String, _ size: UInt64, here: Here, holders: [String],
                     image: ImagePreview? = nil, imageText: String? = nil, imageMarkdown: String? = nil, video: VideoInfo? = nil) -> FileCard {
        let imageInfo = image.map { ImageInfo(width: $0.width, height: $0.height, preview: $0.bytes, text: imageText, markdown: imageMarkdown) }
        return FileCard(hash: hash, name: name, size: size, kind: kind(name: name, image: imageInfo != nil, video: video != nil),
                        image: imageInfo, video: video, here: here, holders: holders, canGet: holders.contains(pc))
    }

    /// The core's `FileKind::of`, which the demo stands in for.
    static func kind(name: String, image: Bool, video: Bool) -> FileKind {
        let suffix = (name as NSString).pathExtension.lowercased()
        if image { return .image }
        if video || ["mp4", "mov", "m4v", "webm", "mkv", "avi"].contains(suffix) { return .video }
        return suffix == "pdf" ? .pdf : .other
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

    @discardableResult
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
        DemoMedia.draw(text, size: size, color: color, at: point, in: context, font: "Noteworthy-Bold")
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

    /// A plotted curve, so there is more than one picture.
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
