//! Turns positioned OCR lines (such as from Windows OCR or Vision line recognition) into clean
//! plain text and structured GitHub-Flavored Markdown.
//!
//! Pure layout geometry with no I/O, so every heuristic is testable on every platform.

/// Axis-aligned box in top-left image pixel coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OcrBox {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl OcrBox {
    pub fn right(self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(self) -> f32 {
        self.y + self.height
    }

    pub fn center_y(self) -> f32 {
        self.y + self.height * 0.5
    }

    fn union(self, other: Self) -> Self {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        let right = self.right().max(other.right());
        let bottom = self.bottom().max(other.bottom());
        Self { x, y, width: (right - x).max(0.0), height: (bottom - y).max(0.0) }
    }
}

/// One recognized word or segment within a line.
#[derive(Debug, Clone, PartialEq)]
pub struct OcrWord {
    pub text: String,
    pub bounds: OcrBox,
}

/// One recognized line with its bounding box and optional word boxes.
#[derive(Debug, Clone, PartialEq)]
pub struct OcrLine {
    pub text: String,
    pub bounds: OcrBox,
    pub words: Vec<OcrWord>,
}

/// Both representations of recognized image text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OcrDocument {
    pub text: String,
    pub markdown: String,
}

#[derive(Debug, Clone)]
struct VisualRow {
    bounds: OcrBox,
    cells: Vec<RowCell>,
    raw_text: String,
}

#[derive(Debug, Clone)]
struct RowCell {
    text: String,
    bounds: OcrBox,
}

/// Reconstructs plain text and structured GFM Markdown from OCR lines in top-left pixel space.
pub fn reconstruct(lines: &[OcrLine]) -> OcrDocument {
    let cleaned = normalize_lines(lines);
    if cleaned.is_empty() {
        return OcrDocument { text: String::new(), markdown: String::new() };
    }

    let median_h = median_height(&cleaned);
    let rows = group_visual_rows(cleaned, median_h);
    let left_margin = rows.iter().map(|r| r.bounds.x).fold(f32::INFINITY, f32::min);
    let max_width = rows.iter().map(|r| r.bounds.width).fold(0.0_f32, f32::max);

    let plain_text = rows.iter().map(|r| r.raw_text.as_str()).collect::<Vec<_>>().join("\n");

    let mut blocks: Vec<String> = Vec::new();
    let mut i = 0;
    while i < rows.len() {
        // 1. Multi-column aligned GFM table (at least 2 consecutive multi-cell rows).
        if let Some((table_md, consumed)) = try_table(&rows[i..]) {
            blocks.push(table_md);
            i += consumed;
            continue;
        }

        // 2. Code block (2+ consecutive code-like lines).
        if let Some((code_md, consumed)) = try_code_block(&rows[i..], left_margin, median_h) {
            blocks.push(code_md);
            i += consumed;
            continue;
        }

        // 3. Bullet or numbered list.
        if let Some((list_md, consumed)) = try_list(&rows[i..], median_h) {
            blocks.push(list_md);
            i += consumed;
            continue;
        }

        // 4. Standalone tall heading.
        if let Some(heading_md) = try_heading(&rows[i], median_h, rows.get(i + 1)) {
            blocks.push(heading_md);
            i += 1;
            continue;
        }

        // 5. Paragraph (merge closely spaced wrapped lines).
        let (para_md, consumed) = consume_paragraph(&rows[i..], left_margin, max_width, median_h);
        blocks.push(para_md);
        i += consumed;
    }

    OcrDocument { text: plain_text, markdown: blocks.join("\n\n") }
}

fn normalize_lines(lines: &[OcrLine]) -> Vec<OcrLine> {
    let mut out: Vec<OcrLine> = lines
        .iter()
        .filter_map(|line| {
            let trimmed = line.text.trim();
            if trimmed.is_empty() || line.bounds.height <= 0.0 || line.bounds.width <= 0.0 {
                return None;
            }
            let words: Vec<OcrWord> = line
                .words
                .iter()
                .filter(|w| !w.text.trim().is_empty() && w.bounds.width > 0.0 && w.bounds.height > 0.0)
                .map(|w| OcrWord { text: w.text.trim().to_owned(), bounds: w.bounds })
                .collect();
            Some(OcrLine { text: trimmed.to_owned(), bounds: line.bounds, words })
        })
        .collect();

    out.sort_by(|a, b| {
        a.bounds
            .y
            .total_cmp(&b.bounds.y)
            .then_with(|| a.bounds.x.total_cmp(&b.bounds.x))
    });
    out
}

fn median_height(lines: &[OcrLine]) -> f32 {
    let mut heights: Vec<f32> = lines.iter().map(|l| l.bounds.height).collect();
    heights.sort_by(f32::total_cmp);
    heights[heights.len() / 2].max(1.0)
}

/// Groups lines whose vertical centers overlap into visual rows and splits wide gaps into cells.
fn group_visual_rows(lines: Vec<OcrLine>, median_h: f32) -> Vec<VisualRow> {
    let mut grouped: Vec<Vec<OcrLine>> = Vec::new();
    for line in lines {
        let same_row = grouped.last().is_some_and(|row| {
            let avg_cy = row.iter().map(|l| l.bounds.center_y()).sum::<f32>() / row.len() as f32;
            let avg_h = row.iter().map(|l| l.bounds.height).sum::<f32>() / row.len() as f32;
            (line.bounds.center_y() - avg_cy).abs() <= avg_h.min(line.bounds.height) * 0.55
        });
        if same_row {
            grouped.last_mut().expect("non-empty group").push(line);
        } else {
            grouped.push(vec![line]);
        }
    }

    let mut rows = Vec::with_capacity(grouped.len());
    for mut row_lines in grouped {
        row_lines.sort_by(|a, b| a.bounds.x.total_cmp(&b.bounds.x));
        let row_h = row_lines
            .iter()
            .map(|l| l.bounds.height)
            .fold(median_h, f32::max);
        let col_gap = (row_h * 1.8).max(median_h * 1.8);

        // Extract ordered segments from word boxes when present, else line boxes.
        let mut segments: Vec<RowCell> = Vec::new();
        for line in &row_lines {
            if line.words.is_empty() {
                segments.push(RowCell { text: line.text.clone(), bounds: line.bounds });
            } else {
                let mut words = line.words.clone();
                words.sort_by(|a, b| a.bounds.x.total_cmp(&b.bounds.x));
                for word in words {
                    segments.push(RowCell { text: word.text, bounds: word.bounds });
                }
            }
        }

        let mut cells: Vec<RowCell> = Vec::new();
        for seg in segments {
            if let Some(prev) = cells.last_mut() {
                let gap = seg.bounds.x - prev.bounds.right();
                if gap < col_gap {
                    prev.text = join_inline(&prev.text, &seg.text);
                    prev.bounds = prev.bounds.union(seg.bounds);
                    continue;
                }
            }
            cells.push(seg);
        }

        let bounds = cells
            .iter()
            .map(|c| c.bounds)
            .reduce(OcrBox::union)
            .expect("row has at least one cell");
        let raw_text = cells.iter().map(|c| c.text.as_str()).collect::<Vec<_>>().join("  ");
        rows.push(VisualRow { bounds, cells, raw_text });
    }
    rows
}

fn try_table(rows: &[VisualRow]) -> Option<(String, usize)> {
    if rows.len() < 2 || rows[0].cells.len() < 2 {
        return None;
    }

    // Build column intervals from consecutive multi-cell rows that align into shared columns.
    let mut col_ranges: Vec<(f32, f32)> =
        rows[0].cells.iter().map(|c| (c.bounds.x, c.bounds.right())).collect();
    let mut count = 1;

    for row in &rows[1..] {
        if row.cells.len() < 2 {
            break;
        }
        // Check vertical continuity: don't bridge across huge unrelated gaps.
        let prev = &rows[count - 1];
        let v_gap = row.bounds.y - prev.bounds.bottom();
        if v_gap > prev.bounds.height.max(row.bounds.height) * 3.0 {
            break;
        }

        if !fits_columns(&row.cells, &mut col_ranges) {
            break;
        }
        count += 1;
    }

    if count < 2 || col_ranges.len() < 2 {
        return None;
    }

    // Place each row's cells into its matched column slot.
    let num_cols = col_ranges.len();
    let mut grid: Vec<Vec<String>> = Vec::with_capacity(count);
    for row in &rows[..count] {
        let mut line_cells = vec![String::new(); num_cols];
        for cell in &row.cells {
            let col = nearest_column(cell.bounds, &col_ranges);
            if line_cells[col].is_empty() {
                line_cells[col] = escape_table_cell(&cell.text);
            } else {
                line_cells[col] = join_inline(&line_cells[col], &escape_table_cell(&cell.text));
            }
        }
        grid.push(line_cells);
    }

    let mut md = Vec::with_capacity(count + 1);
    md.push(format!("| {} |", grid[0].join(" | ")));
    md.push(format!("| {} |", vec!["---"; num_cols].join(" | ")));
    for row_cells in &grid[1..] {
        md.push(format!("| {} |", row_cells.join(" | ")));
    }
    Some((md.join("\n"), count))
}

fn fits_columns(cells: &[RowCell], cols: &mut Vec<(f32, f32)>) -> bool {
    let mut matched = 0usize;
    let mut new_cols = cols.clone();
    for cell in cells {
        let tol = cell.bounds.height * 1.5;
        if let Some(existing) = new_cols.iter_mut().find(|(l, r)| {
            cell.bounds.x <= *r + tol && cell.bounds.right() >= *l - tol
        }) {
            existing.0 = existing.0.min(cell.bounds.x);
            existing.1 = existing.1.max(cell.bounds.right());
            matched += 1;
        } else if new_cols.len() < 8 {
            new_cols.push((cell.bounds.x, cell.bounds.right()));
        } else {
            return false;
        }
    }
    if matched < 2 {
        return false;
    }
    new_cols.sort_by(|a, b| a.0.total_cmp(&b.0));
    *cols = new_cols;
    true
}

fn nearest_column(bounds: OcrBox, cols: &[(f32, f32)]) -> usize {
    let center = bounds.x + bounds.width * 0.5;
    cols.iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            let da = ((a.0 + a.1) * 0.5 - center).abs();
            let db = ((b.0 + b.1) * 0.5 - center).abs();
            da.total_cmp(&db)
        })
        .map_or(0, |(idx, _)| idx)
}

fn escape_table_cell(text: &str) -> String {
    text.replace('|', "\\|").replace('\n', " ")
}

fn try_code_block(rows: &[VisualRow], left_margin: f32, median_h: f32) -> Option<(String, usize)> {
    if rows.len() < 2 || !is_code_line(&rows[0].raw_text) {
        return None;
    }
    let mut count = 1;
    let mut strong_hits = usize::from(is_strong_code_line(&rows[0].raw_text));
    for idx in 1..rows.len() {
        let prev = &rows[idx - 1];
        let cur = &rows[idx];
        let v_gap = cur.bounds.y - prev.bounds.bottom();
        if v_gap > median_h * 2.4 {
            break;
        }
        let indented = cur.bounds.x - left_margin > median_h * 0.9;
        if is_code_line(&cur.raw_text) || (indented && cur.raw_text.len() <= 100) {
            if is_strong_code_line(&cur.raw_text) {
                strong_hits += 1;
            }
            count += 1;
        } else {
            break;
        }
    }
    if count < 2 || strong_hits < 2 {
        return None;
    }

    let base_x = rows[..count].iter().map(|r| r.bounds.x).fold(f32::INFINITY, f32::min);
    let indent_unit = (median_h * 0.6).max(6.0);
    let mut lines = Vec::with_capacity(count + 2);
    lines.push("```".to_owned());
    for row in &rows[..count] {
        let spaces = (((row.bounds.x - base_x).max(0.0) / indent_unit).round() as usize).min(16);
        lines.push(format!("{}{}", " ".repeat(spaces), row.raw_text));
    }
    lines.push("```".to_owned());
    Some((lines.join("\n"), count))
}

fn is_strong_code_line(line: &str) -> bool {
    let trimmed = line.trim();
    let prefixes = [
        "fn ", "pub fn ", "pub struct ", "struct ", "impl ", "let ", "const ", "func ", "class ",
        "def ", "import ", "from ", "return ", "export ", "#include", "async ", "if let ",
        "match ", "for ", "while ", "//", "/*",
    ];
    if prefixes.iter().any(|p| trimmed.starts_with(p)) {
        return true;
    }
    let tokens = ["->", "=>", "::", ");", "};", "()", "{", "}", "&&", "||", "=="];
    tokens.iter().any(|t| trimmed.contains(t))
}

fn is_code_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return false;
    }
    if is_strong_code_line(trimmed) {
        return true;
    }
    // Single-brace or punctuation-ended parameter/statement lines inside a block.
    matches!(trimmed, "{" | "}" | ");" | "}," | "});")
        || (trimmed.ends_with(',') && trimmed.contains(':'))
        || trimmed.ends_with(';')
}

fn try_list(rows: &[VisualRow], median_h: f32) -> Option<(String, usize)> {
    parse_list_item(&rows[0].raw_text)?;
    let base_x = rows[0].bounds.x;
    let indent_step = (median_h * 1.1).max(12.0);
    let mut items: Vec<(usize, String, String)> = Vec::new();
    let mut count = 0;

    while count < rows.len() {
        let row = &rows[count];
        if count > 0 {
            let prev = &rows[count - 1];
            if row.bounds.y - prev.bounds.bottom() > median_h * 2.2 {
                break;
            }
        }
        if let Some((marker, body)) = parse_list_item(&row.raw_text) {
            let level = (((row.bounds.x - base_x).max(0.0) / indent_step).floor() as usize).min(3);
            items.push((level, marker, body));
            count += 1;
        } else if let Some(last) = items.last_mut() {
            // Wrapped continuation line indented past the list marker.
            let prev = &rows[count - 1];
            let wrapped = row.bounds.y - prev.bounds.bottom() <= median_h * 0.9
                && row.bounds.x >= base_x + median_h * 0.4;
            if wrapped {
                last.2 = join_inline(&last.2, &row.raw_text);
                count += 1;
            } else {
                break;
            }
        } else {
            break;
        }
    }

    let rendered = items
        .into_iter()
        .map(|(level, marker, body)| format!("{}{marker} {body}", "  ".repeat(level)))
        .collect::<Vec<_>>()
        .join("\n");
    Some((rendered, count))
}

fn parse_list_item(line: &str) -> Option<(String, String)> {
    let trimmed = line.trim();
    for bullet in ["• ", "· ", "▪ ", "◦ ", "‣ ", "- ", "* ", "– ", "— "] {
        if let Some(rest) = trimmed.strip_prefix(bullet) {
            let body = rest.trim();
            if !body.is_empty() {
                return Some(("-".into(), body.to_owned()));
            }
        }
    }
    for bullet in ['•', '▪', '◦', '‣'] {
        if let Some(rest) = trimmed.strip_prefix(bullet) {
            let body = rest.trim();
            if !body.is_empty() {
                return Some(("-".into(), body.to_owned()));
            }
        }
    }
    // Numbered items: "1. foo", "1) foo", "(1) foo".
    let rest_after_open = trimmed.strip_prefix('(').unwrap_or(trimmed);
    let digits_len = rest_after_open.bytes().take_while(u8::is_ascii_digit).count();
    if (1..=3).contains(&digits_len) {
        let num = &rest_after_open[..digits_len];
        let after_num = &rest_after_open[digits_len..];
        let after_sep = if trimmed.starts_with('(') {
            after_num.strip_prefix(") ")
        } else {
            after_num.strip_prefix(". ").or_else(|| after_num.strip_prefix(") "))
        };
        if let Some(body) = after_sep.map(str::trim).filter(|b| !b.is_empty()) {
            return Some((format!("{num}."), body.to_owned()));
        }
    }
    None
}

fn try_heading(row: &VisualRow, median_h: f32, next: Option<&VisualRow>) -> Option<String> {
    if row.cells.len() != 1 || row.raw_text.chars().count() > 80 {
        return None;
    }
    let ratio = row.bounds.height / median_h;
    if ratio < 1.32 {
        return None;
    }
    // A heading should not be mid-sentence with trailing terminal punctuation like comma.
    if row.raw_text.ends_with([',', '，', ';', '；']) {
        return None;
    }
    // If the immediately following line is the same tall size and tightly wrapped, leave to paragraph.
    if let Some(next) = next {
        let v_gap = next.bounds.y - row.bounds.bottom();
        if (next.bounds.height / median_h) >= 1.32 && v_gap <= row.bounds.height * 0.5 {
            return None;
        }
    }
    let level = if ratio >= 1.65 { "#" } else { "##" };
    Some(format!("{level} {}", row.raw_text))
}

fn consume_paragraph(
    rows: &[VisualRow],
    left_margin: f32,
    max_width: f32,
    median_h: f32,
) -> (String, usize) {
    let mut text = rows[0].raw_text.clone();
    let mut count = 1;

    while count < rows.len() {
        let prev = &rows[count - 1];
        let cur = &rows[count];
        // Stop before another structural block.
        if try_table(&rows[count..]).is_some()
            || parse_list_item(&cur.raw_text).is_some()
            || try_heading(cur, median_h, rows.get(count + 1)).is_some()
            || try_code_block(&rows[count..], left_margin, median_h).is_some()
        {
            break;
        }
        let v_gap = cur.bounds.y - prev.bounds.bottom();
        let line_h = prev.bounds.height.max(cur.bounds.height);
        let new_indent = cur.bounds.x - left_margin > median_h * 1.4
            && (cur.bounds.x - prev.bounds.x) > median_h * 1.0;
        let prev_short_line =
            max_width > 0.0 && prev.bounds.width < max_width * 0.62 && ends_sentence(&prev.raw_text);
        if v_gap > line_h * 0.9 || new_indent || prev_short_line {
            break;
        }
        text = join_inline(&text, &cur.raw_text);
        count += 1;
    }

    (text, count)
}

fn ends_sentence(text: &str) -> bool {
    text.trim_end().ends_with(['.', '!', '?', '。', '！', '？', ':', '：'])
}

/// Joins two inline fragments without inserting spaces between CJK characters.
fn join_inline(left: &str, right: &str) -> String {
    let left = left.trim_end();
    let right = right.trim_start();
    if left.is_empty() {
        return right.to_owned();
    }
    if right.is_empty() {
        return left.to_owned();
    }
    let last = left.chars().last().expect("non-empty");
    let first = right.chars().next().expect("non-empty");
    if is_cjk(last) && is_cjk(first) {
        format!("{left}{right}")
    } else {
        format!("{left} {right}")
    }
}

fn is_cjk(c: char) -> bool {
    matches!(
        c as u32,
        0x3000..=0x303F
            | 0x3040..=0x30FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0xFF00..=0xFFEF
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str, x: f32, y: f32, w: f32, h: f32) -> OcrLine {
        OcrLine { text: text.into(), bounds: OcrBox { x, y, width: w, height: h }, words: vec![] }
    }

    #[test]
    fn reconstructs_documents_tables_lists_code_and_cjk() {
        // 1. Heading + paragraph + list + GFM table.
        let doc = reconstruct(&[
            line("Probe Calibration Summary", 20.0, 10.0, 320.0, 34.0),
            line("Verify zero-offset before running", 20.0, 62.0, 360.0, 18.0),
            line("the 40 kHz sweep on the bench unit.", 20.0, 86.0, 340.0, 18.0),
            line("• Ambient temperature held at 23.5 C", 20.0, 128.0, 310.0, 18.0),
            line("• Gain locked to +12 dB", 20.0, 152.0, 220.0, 18.0),
            line("Channel", 20.0, 200.0, 70.0, 18.0),
            line("Depth (mm)", 150.0, 200.0, 95.0, 18.0),
            line("Status", 300.0, 200.0, 60.0, 18.0),
            line("CH-01", 20.0, 226.0, 55.0, 18.0),
            line("14.20", 150.0, 226.0, 48.0, 18.0),
            line("PASS | OK", 300.0, 226.0, 80.0, 18.0),
        ]);
        assert_eq!(
            doc.markdown,
            "# Probe Calibration Summary\n\n\
             Verify zero-offset before running the 40 kHz sweep on the bench unit.\n\n\
             - Ambient temperature held at 23.5 C\n\
             - Gain locked to +12 dB\n\n\
             | Channel | Depth (mm) | Status |\n\
             | --- | --- | --- |\n\
             | CH-01 | 14.20 | PASS \\| OK |"
        );
        assert!(doc.text.contains("Probe Calibration Summary"));
        assert!(doc.text.contains("CH-01"));

        // 2. Code block with indentation preserved.
        let code = reconstruct(&[
            line("pub fn set_image_ocr(id: EntryId) -> Result<()> {", 20.0, 10.0, 380.0, 16.0),
            line("let ok = true;", 40.0, 32.0, 120.0, 16.0),
            line("Ok(())", 40.0, 54.0, 60.0, 16.0),
            line("}", 20.0, 76.0, 12.0, 16.0),
        ]);
        assert!(code.markdown.starts_with("```\npub fn set_image_ocr"));
        assert!(code.markdown.contains("  let ok = true;"));
        assert!(code.markdown.ends_with("\n```"));

        // 3. CJK wrapped paragraph joins without extra spaces; empty input stays empty.
        let cjk = reconstruct(&[
            line("这是一段中文截图识别测试", 20.0, 10.0, 260.0, 18.0),
            line("换行后不应该出现多余空格。", 20.0, 34.0, 240.0, 18.0),
        ]);
        assert_eq!(cjk.markdown, "这是一段中文截图识别测试换行后不应该出现多余空格。");
        assert_eq!(reconstruct(&[]), OcrDocument { text: String::new(), markdown: String::new() });
    }
}
