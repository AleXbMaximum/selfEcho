import Foundation

/// Both plain text (for search and copy text) and structured GitHub-Flavored Markdown.
public struct OCRResult: Equatable, Sendable {
    public let text: String
    public let markdown: String

    public init(text: String, markdown: String) {
        self.text = text
        self.markdown = markdown
    }
}

/// Structured block produced by Vision's document recognizer, in top-down reading order.
public enum OCRDocumentBlock: Equatable, Sendable {
    case title(String)
    case paragraph(String)
    case list([OCRListItem])
    case table([[String]])
    case code([String])
}

public struct OCRListItem: Equatable, Sendable {
    public let ordered: Bool
    public let marker: String
    public let text: String

    public init(ordered: Bool, marker: String, text: String) {
        self.ordered = ordered
        self.marker = marker
        self.text = text
    }
}

/// Positioned text line in top-left normalized or pixel coordinates (for fallback line OCR).
public struct OCRPositionedLine: Equatable, Sendable {
    public let text: String
    public let x: Double
    public let y: Double
    public let width: Double
    public let height: Double

    public init(text: String, x: Double, y: Double, width: Double, height: Double) {
        self.text = text
        self.x = x
        self.y = y
        self.width = width
        self.height = height
    }
}

/// Pure formatting rules that turn Vision document blocks or positioned lines into plain text and
/// clean GitHub-Flavored Markdown.
public enum DocumentMarkdownFormatter {
    public static func format(blocks: [OCRDocumentBlock]) -> OCRResult? {
        var plainParts: [String] = []
        var mdParts: [String] = []

        for block in blocks {
            switch block {
            case .title(let raw):
                let text = cleanInline(raw)
                guard !text.isEmpty else { continue }
                plainParts.append(text)
                mdParts.append("# \(text)")
            case .paragraph(let raw):
                let text = cleanParagraph(raw)
                guard !text.isEmpty else { continue }
                plainParts.append(text)
                mdParts.append(text)
            case .list(let items):
                let cleaned = items.compactMap { item -> (String, String)? in
                    let body = cleanInline(item.text)
                    guard !body.isEmpty else { return nil }
                    let prefix = item.ordered ? normalizedOrderedMarker(item.marker) : "-"
                    return (prefix, body)
                }
                guard !cleaned.isEmpty else { continue }
                plainParts.append(cleaned.map(\.1).joined(separator: "\n"))
                mdParts.append(cleaned.map { "\($0.0) \($0.1)" }.joined(separator: "\n"))
            case .table(let rows):
                let normalized = normalizeTable(rows)
                guard !normalized.isEmpty else { continue }
                let cols = normalized[0].count
                plainParts.append(normalized.map { $0.joined(separator: "\t") }.joined(separator: "\n"))
                var mdLines: [String] = []
                mdLines.append("| " + normalized[0].map(escapeCell).joined(separator: " | ") + " |")
                mdLines.append("| " + Array(repeating: "---", count: cols).joined(separator: " | ") + " |")
                for row in normalized.dropFirst() {
                    mdLines.append("| " + row.map(escapeCell).joined(separator: " | ") + " |")
                }
                mdParts.append(mdLines.joined(separator: "\n"))
            case .code(let lines):
                let nonEmpty = lines.drop { $0.trimmingCharacters(in: .whitespaces).isEmpty }
                guard !nonEmpty.isEmpty else { continue }
                let body = nonEmpty.joined(separator: "\n")
                plainParts.append(body)
                mdParts.append("```\n\(body)\n```")
            }
        }

        let plain = plainParts.joined(separator: "\n").trimmingCharacters(in: .whitespacesAndNewlines)
        let markdown = mdParts.joined(separator: "\n\n").trimmingCharacters(in: .whitespacesAndNewlines)
        guard !plain.isEmpty || !markdown.isEmpty else { return nil }
        return OCRResult(text: plain, markdown: markdown.isEmpty ? plain : markdown)
    }

    /// Fallback layout-to-Markdown formatter for line-level OCR (short UI snippets, code blocks).
    public static func format(lines: [OCRPositionedLine]) -> OCRResult? {
        let trimmedLines: [OCRPositionedLine] = lines.compactMap { line in
            let text = line.text.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !text.isEmpty, line.height > 0, line.width > 0 else { return nil }
            return OCRPositionedLine(text: text, x: line.x, y: line.y, width: line.width, height: line.height)
        }
        let valid: [OCRPositionedLine] = trimmedLines.sorted { lhs, rhs in
            lhs.y == rhs.y ? lhs.x < rhs.x : lhs.y < rhs.y
        }
        guard !valid.isEmpty else { return nil }

        let heights = valid.map(\.height).sorted()
        let medianH = max(0.001, heights[heights.count / 2])
        let plain = valid.map(\.text).joined(separator: "\n")

        // Detect code snippets: at least 2 strong code lines across the selection.
        let strongCodeCount = valid.filter { isStrongCodeLine($0.text) }.count
        if valid.count >= 2 && strongCodeCount >= 2 && Double(strongCodeCount) / Double(valid.count) >= 0.45 {
            let minX = valid.map(\.x).min() ?? 0
            let step = max(0.006, medianH * 0.6)
            let indented = valid.map { line -> String in
                let spaces = min(16, max(0, Int(((line.x - minX) / step).rounded())))
                return String(repeating: " ", count: spaces) + line.text
            }
            return OCRResult(text: plain, markdown: "```\n\(indented.joined(separator: "\n"))\n```")
        }

        var blocks: [OCRDocumentBlock] = []
        var i = 0
        while i < valid.count {
            let line = valid[i]
            if let (ordered, marker, body) = parseListLine(line.text) {
                var items = [OCRListItem(ordered: ordered, marker: marker, text: body)]
                i += 1
                while i < valid.count, let next = parseListLine(valid[i].text) {
                    items.append(OCRListItem(ordered: next.0, marker: next.1, text: next.2))
                    i += 1
                }
                blocks.append(.list(items))
                continue
            }
            if line.height / medianH >= 1.35 && line.text.count <= 80 {
                blocks.append(.title(line.text))
                i += 1
                continue
            }
            var merged = line.text
            var prev = line
            i += 1
            while i < valid.count {
                let cur = valid[i]
                let gap = cur.y - (prev.y + prev.height)
                if gap > max(prev.height, cur.height) * 0.9 || parseListLine(cur.text) != nil || cur.height / medianH >= 1.35 {
                    break
                }
                merged = joinInline(merged, cur.text)
                prev = cur
                i += 1
            }
            blocks.append(.paragraph(merged))
        }
        return format(blocks: blocks)
    }

    private static func normalizeTable(_ rows: [[String]]) -> [[String]] {
        let cleaned = rows.map { row in row.map(cleanInline) }.filter { row in row.contains { !$0.isEmpty } }
        guard let maxCols = cleaned.map(\.count).max(), maxCols >= 1 else { return [] }
        return cleaned.map { row in
            row.count == maxCols ? row : row + Array(repeating: "", count: maxCols - row.count)
        }
    }

    private static func escapeCell(_ text: String) -> String {
        text.replacingOccurrences(of: "|", with: "\\|").replacingOccurrences(of: "\n", with: " ")
    }

    private static func normalizedOrderedMarker(_ raw: String) -> String {
        let digits = raw.filter(\.isNumber)
        return digits.isEmpty ? "1." : "\(digits)."
    }

    private static func cleanInline(_ raw: String) -> String {
        raw.replacingOccurrences(of: "\r\n", with: "\n")
            .split(whereSeparator: \.isNewline)
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty }
            .reduce("") { acc, part in acc.isEmpty ? part : joinInline(acc, part) }
    }

    private static func cleanParagraph(_ raw: String) -> String {
        cleanInline(raw)
    }

    private static func joinInline(_ left: String, _ right: String) -> String {
        guard let last = left.last, let first = right.first else { return left + right }
        if isCJK(last) && isCJK(first) {
            return left + right
        }
        return "\(left) \(right)"
    }

    private static func isCJK(_ character: Character) -> Bool {
        guard let scalar = character.unicodeScalars.first else { return false }
        switch scalar.value {
        case 0x3000...0x303F, 0x3040...0x30FF, 0x3400...0x4DBF, 0x4E00...0x9FFF, 0xF900...0xFAFF, 0xFF00...0xFFEF:
            return true
        default:
            return false
        }
    }

    private static func parseListLine(_ line: String) -> (Bool, String, String)? {
        for prefix in ["• ", "· ", "▪ ", "◦ ", "- ", "* "] {
            if line.hasPrefix(prefix) {
                let body = String(line.dropFirst(prefix.count)).trimmingCharacters(in: .whitespaces)
                if !body.isEmpty { return (false, "-", body) }
            }
        }
        if let first = line.first, "•▪◦".contains(first) {
            let body = String(line.dropFirst()).trimmingCharacters(in: .whitespaces)
            if !body.isEmpty { return (false, "-", body) }
        }
        let digits = line.prefix(while: \.isNumber)
        if !digits.isEmpty && digits.count <= 3 {
            let rest = line.dropFirst(digits.count)
            if rest.hasPrefix(". ") || rest.hasPrefix(") ") {
                let body = String(rest.dropFirst(2)).trimmingCharacters(in: .whitespaces)
                if !body.isEmpty { return (true, "\(digits).", body) }
            }
        }
        return nil
    }

    private static func isStrongCodeLine(_ line: String) -> Bool {
        let prefixes = ["fn ", "pub ", "struct ", "impl ", "let ", "const ", "func ", "class ", "def ", "import ", "return ", "//", "/*"]
        if prefixes.contains(where: { line.hasPrefix($0) }) { return true }
        let tokens = ["->", "=>", "::", ");", "};", "()", "{", "}", "&&", "||", "=="]
        return tokens.contains(where: { line.contains($0) })
    }
}
