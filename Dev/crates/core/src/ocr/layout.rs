//! Finds the blocks of a page in positioned lines: first the columns, then the rows of each, then
//! tables, code, lists, headings and paragraphs in the rows. Every threshold scales with the median
//! line height, so the same page reads the same at any size and wherever its origin is.

use super::join_inline;
use crate::api::{OcrBlock, OcrBox, OcrLine, OcrListItem};

/// Line heights between two words that belong to different pieces of a line, and so the narrowest
/// gutter between two columns.
const PIECE_GAP: f32 = 1.0;
/// Line heights between two cells of a table row.
const CELL_GAP: f32 = 1.8;
const HEADING_RATIO: f32 = 1.32;
const TITLE_RATIO: f32 = 1.65;
/// Most lines of a column of prose are at least this long, in characters. Key and value tables,
/// file lists and chat bubbles hold shorter ones and are read across the page.
const PROSE_LINE_CHARS: usize = 20;
/// Most lines of a column of prose fill at least this much of its width, as wrapped text does.
const PROSE_LINE_FILL: f32 = 0.75;
const MAX_TABLE_COLUMNS: usize = 8;

impl OcrBox {
    fn right(self) -> f32 {
        self.x + self.width
    }

    fn bottom(self) -> f32 {
        self.y + self.height
    }

    fn center_y(self) -> f32 {
        self.y + self.height * 0.5
    }

    fn union(self, other: Self) -> Self {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        let right = self.right().max(other.right());
        let bottom = self.bottom().max(other.bottom());
        Self { x, y, width: right - x, height: bottom - y }
    }

    fn usable(self) -> bool {
        [self.x, self.y, self.width, self.height].iter().all(|v| v.is_finite())
            && self.width > 0.0
            && self.height > 0.0
    }
}

/// Text that stands apart along a line: a whole line, or the words of one up to a wide gap.
#[derive(Debug, Clone)]
struct Piece {
    text: String,
    bounds: OcrBox,
}

/// Pieces side by side, with those close together joined into cells.
struct Row {
    bounds: OcrBox,
    cells: Vec<Piece>,
    text: String,
}

enum Region {
    /// Rows read across the page.
    Flow(Vec<Vec<Piece>>),
    /// Columns of text, each read top to bottom before the next.
    Columns(Vec<Vec<Piece>>),
}

pub(super) fn blocks(lines: &[OcrLine]) -> Vec<OcrBlock> {
    let lines: Vec<&OcrLine> =
        lines.iter().filter(|l| !l.text.trim().is_empty() && l.bounds.usable()).collect();
    let mut heights: Vec<f32> = lines.iter().map(|l| l.bounds.height).collect();
    heights.sort_by(f32::total_cmp);
    let Some(median) = heights.get(heights.len() / 2) else { return Vec::new() };
    let line_height = median.max(1.0);

    let pieces = lines.iter().flat_map(|l| pieces(l, line_height)).collect();
    let mut blocks = Vec::new();
    for region in regions(bands(pieces), line_height) {
        match region {
            Region::Flow(bands) => read(&rows(bands, line_height), line_height, &mut blocks),
            Region::Columns(columns) => {
                for column in columns {
                    read(&rows(self::bands(column), line_height), line_height, &mut blocks);
                }
            }
        }
    }
    blocks
}

fn pieces(line: &OcrLine, line_height: f32) -> Vec<Piece> {
    let mut words: Vec<Piece> = line
        .words
        .iter()
        .filter(|w| !w.text.trim().is_empty() && w.bounds.usable())
        .map(|w| Piece { text: w.text.trim().to_owned(), bounds: w.bounds })
        .collect();
    if words.is_empty() {
        return vec![Piece { text: line.text.trim().to_owned(), bounds: line.bounds }];
    }
    words.sort_by(|a, b| a.bounds.x.total_cmp(&b.bounds.x));
    joined_within(words, line_height * PIECE_GAP)
}

/// Joins pieces of one row, sorted left to right, that are less than `gap` apart.
fn joined_within(sorted: Vec<Piece>, gap: f32) -> Vec<Piece> {
    let mut joined: Vec<Piece> = Vec::with_capacity(sorted.len());
    for piece in sorted {
        match joined.last_mut() {
            Some(last) if piece.bounds.x - last.bounds.right() < gap => {
                last.text = join_inline(&last.text, &piece.text);
                last.bounds = last.bounds.union(piece.bounds);
            }
            _ => joined.push(piece),
        }
    }
    joined
}

/// Pieces at the same height, top to bottom, each band left to right.
fn bands(mut pieces: Vec<Piece>) -> Vec<Vec<Piece>> {
    pieces.sort_by(|a, b| {
        a.bounds.y.total_cmp(&b.bounds.y).then_with(|| a.bounds.x.total_cmp(&b.bounds.x))
    });
    let mut bands: Vec<Vec<Piece>> = Vec::new();
    for piece in pieces {
        match bands.last_mut() {
            Some(band) if beside(band, &piece) => band.push(piece),
            _ => bands.push(vec![piece]),
        }
    }
    for band in &mut bands {
        band.sort_by(|a, b| a.bounds.x.total_cmp(&b.bounds.x));
    }
    bands
}

fn beside(band: &[Piece], piece: &Piece) -> bool {
    let count = band.len() as f32;
    let center = band.iter().map(|p| p.bounds.center_y()).sum::<f32>() / count;
    let height = band.iter().map(|p| p.bounds.height).sum::<f32>() / count;
    (piece.bounds.center_y() - center).abs() <= height.min(piece.bounds.height) * 0.55
}

/// Splits the page where consecutive bands of prose leave the same stretch of it empty, the gutter
/// between columns. Anything else is read across the page.
fn regions(bands: Vec<Vec<Piece>>, line_height: f32) -> Vec<Region> {
    let gutter = line_height * PIECE_GAP;
    let mut regions = Vec::new();
    let mut flow = Vec::new();
    let mut start = 0;
    while start < bands.len() {
        if let Some((count, columns)) = columns_from(&bands[start..], gutter) {
            if !flow.is_empty() {
                regions.push(Region::Flow(std::mem::take(&mut flow)));
            }
            regions.push(Region::Columns(columns));
            start += count;
        } else {
            flow.push(bands[start].clone());
            start += 1;
        }
    }
    if !flow.is_empty() {
        regions.push(Region::Flow(flow));
    }
    regions
}

/// Columns of prose that start at the first band, and how many bands they take. Most of the bands
/// hold a piece in every column, which chat bubbles on alternate sides do not, and most lines of
/// each column are long and fill it, which the cells of a table do not.
fn columns_from(bands: &[Vec<Piece>], gutter: f32) -> Option<(usize, Vec<Vec<Piece>>)> {
    let mut cover = Cover { spans: Vec::new(), gutter };
    cover.add(&bands[0]);
    let mut count = 1;
    for band in &bands[1..] {
        let mut wider = cover.clone();
        wider.add(band);
        if wider.spans.len() < 2 {
            break;
        }
        cover = wider;
        count += 1;
    }
    if cover.spans.len() < 2 || count < 2 {
        return None;
    }
    let span_of =
        |piece: &Piece| cover.spans.iter().filter(|(from, _)| piece.bounds.x >= *from).count() - 1;
    let full = bands[..count]
        .iter()
        .filter(|band| {
            let mut held = vec![false; cover.spans.len()];
            band.iter().for_each(|piece| held[span_of(piece)] = true);
            held.iter().all(|held| *held)
        })
        .count();
    if !most(full, count) {
        return None;
    }
    let mut columns = vec![Vec::new(); cover.spans.len()];
    for piece in bands[..count].iter().flatten() {
        columns[span_of(piece)].push(piece.clone());
    }
    let prose = |column: &Vec<Piece>, &(from, to): &(f32, f32)| {
        let long = column.iter().filter(|p| p.text.chars().count() >= PROSE_LINE_CHARS).count();
        let filled = column.iter().filter(|p| p.bounds.width >= (to - from) * PROSE_LINE_FILL);
        most(long, column.len()) && most(filled.count(), column.len())
    };
    columns
        .iter()
        .zip(&cover.spans)
        .all(|(column, span)| prose(column, span))
        .then_some((count, columns))
}

/// At least two thirds.
fn most(some: usize, of: usize) -> bool {
    some * 3 >= of * 2
}

/// What pieces cover along the page, as spans at least a gutter apart.
#[derive(Clone)]
struct Cover {
    spans: Vec<(f32, f32)>,
    gutter: f32,
}

impl Cover {
    /// Spans stay sorted and a gutter apart, so a piece joins every span it comes near.
    fn add(&mut self, pieces: &[Piece]) {
        for piece in pieces {
            let (mut from, mut to) = (piece.bounds.x, piece.bounds.right());
            let gutter = self.gutter;
            self.spans.retain(|&(start, end)| {
                let apart = start - to >= gutter || from - end >= gutter;
                if !apart {
                    from = from.min(start);
                    to = to.max(end);
                }
                apart
            });
            let at = self.spans.partition_point(|&(start, _)| start < from);
            self.spans.insert(at, (from, to));
        }
    }
}

fn rows(bands: Vec<Vec<Piece>>, line_height: f32) -> Vec<Row> {
    bands
        .into_iter()
        .map(|band| {
            let tallest = band.iter().map(|p| p.bounds.height).fold(line_height, f32::max);
            let cells = joined_within(band, tallest * CELL_GAP);
            let bounds = cells
                .iter()
                .map(|c| c.bounds)
                .reduce(OcrBox::union)
                .expect("a band holds at least one piece");
            let text = cells.iter().map(|c| c.text.as_str()).collect::<Vec<_>>().join("  ");
            Row { bounds, cells, text }
        })
        .collect()
}

/// Appends the blocks of rows read top to bottom.
fn read(rows: &[Row], line_height: f32, blocks: &mut Vec<OcrBlock>) {
    let left = rows.iter().map(|r| r.bounds.x).fold(f32::INFINITY, f32::min);
    let widest = rows.iter().map(|r| r.bounds.width).fold(0.0, f32::max);
    // A paragraph's rows, a line each, and the index of its last row.
    let mut paragraph: Option<(String, usize)> = None;
    let mut no_code_before = 0;
    let mut at = 0;
    while at < rows.len() {
        let mut found = table(&rows[at..]);
        if found.is_none() && at >= no_code_before {
            match code(&rows[at..], left, line_height) {
                Ok(code) => found = Some(code),
                Err(no_code) => no_code_before = at + no_code,
            }
        }
        let found = found
            .or_else(|| list(&rows[at..], line_height))
            .or_else(|| heading(&rows[at], line_height, rows.get(at + 1)).map(|h| (h, 1)));
        if let Some((block, consumed)) = found {
            blocks.extend(paragraph.take().map(|(text, _)| OcrBlock::Paragraph { text }));
            blocks.push(block);
            at += consumed;
            continue;
        }
        match &mut paragraph {
            Some((text, last)) if continues(&rows[*last], &rows[at], left, widest, line_height) => {
                text.push('\n');
                text.push_str(&rows[at].text);
                *last = at;
            }
            _ => {
                let open = paragraph.replace((rows[at].text.clone(), at));
                blocks.extend(open.map(|(text, _)| OcrBlock::Paragraph { text }));
            }
        }
        at += 1;
    }
    blocks.extend(paragraph.map(|(text, _)| OcrBlock::Paragraph { text }));
}

fn continues(above: &Row, row: &Row, left: f32, widest: f32, line_height: f32) -> bool {
    let gap = row.bounds.y - above.bounds.bottom();
    let tallest = above.bounds.height.max(row.bounds.height);
    let indented =
        row.bounds.x - left > line_height * 1.4 && row.bounds.x - above.bounds.x > line_height;
    let ended_short = widest > 0.0
        && above.bounds.width < widest * 0.62
        && above.text.trim_end().ends_with(['.', '!', '?', '。', '！', '？', ':', '：']);
    gap <= tallest * 0.9 && !indented && !ended_short
}

/// At least two consecutive rows of two or more cells that line up in columns.
fn table(rows: &[Row]) -> Option<(OcrBlock, usize)> {
    if rows.len() < 2 || rows[0].cells.len() < 2 {
        return None;
    }
    let mut columns: Vec<(f32, f32)> =
        rows[0].cells.iter().map(|c| (c.bounds.x, c.bounds.right())).collect();
    let mut count = 1;
    for row in &rows[1..] {
        let above = &rows[count - 1];
        let far =
            row.bounds.y - above.bounds.bottom() > above.bounds.height.max(row.bounds.height) * 3.0;
        if row.cells.len() < 2 || far || !fits_columns(&row.cells, &mut columns) {
            break;
        }
        count += 1;
    }
    if count < 2 {
        return None;
    }
    let grid = rows[..count]
        .iter()
        .map(|row| {
            let mut cells = vec![String::new(); columns.len()];
            for cell in &row.cells {
                let column = &mut cells[nearest_column(cell.bounds, &columns)];
                *column = join_inline(column, &cell.text);
            }
            cells
        })
        .collect();
    Some((OcrBlock::Table { rows: grid }, count))
}

fn fits_columns(cells: &[Piece], columns: &mut Vec<(f32, f32)>) -> bool {
    let mut matched = 0;
    let mut widened = columns.clone();
    for cell in cells {
        let slack = cell.bounds.height * 1.5;
        let near = widened.iter_mut().find(|(from, to)| {
            cell.bounds.x <= *to + slack && cell.bounds.right() >= *from - slack
        });
        if let Some(column) = near {
            column.0 = column.0.min(cell.bounds.x);
            column.1 = column.1.max(cell.bounds.right());
            matched += 1;
        } else if widened.len() < MAX_TABLE_COLUMNS {
            widened.push((cell.bounds.x, cell.bounds.right()));
        } else {
            return false;
        }
    }
    if matched < 2 {
        return false;
    }
    widened.sort_by(|a, b| a.0.total_cmp(&b.0));
    *columns = widened;
    true
}

fn nearest_column(bounds: OcrBox, columns: &[(f32, f32)]) -> usize {
    let center = bounds.x + bounds.width * 0.5;
    let distance = |(from, to): &(f32, f32)| ((from + to) * 0.5 - center).abs();
    (0..columns.len())
        .min_by(|a, b| distance(&columns[*a]).total_cmp(&distance(&columns[*b])))
        .expect("a table has columns")
}

/// Two or more code-like rows, at least two of them unmistakably code. When none starts here,
/// says how many rows on no code block can start either: each would end where this one did, with
/// fewer of those rows.
fn code(rows: &[Row], left: f32, line_height: f32) -> Result<(OcrBlock, usize), usize> {
    if !is_code_line(&rows[0].text) {
        return Err(1);
    }
    let mut count = 1;
    let mut strong = usize::from(is_strong_code_line(&rows[0].text));
    for pair in rows.windows(2) {
        let (above, row) = (&pair[0], &pair[1]);
        let indented = row.bounds.x - left > line_height * 0.9;
        let continues = row.bounds.y - above.bounds.bottom() <= line_height * 2.4
            && (is_code_line(&row.text) || (indented && row.text.len() <= 100));
        if !continues {
            break;
        }
        strong += usize::from(is_strong_code_line(&row.text));
        count += 1;
    }
    if count < 2 || strong < 2 {
        return Err(count);
    }
    let base = rows[..count].iter().map(|r| r.bounds.x).fold(f32::INFINITY, f32::min);
    let indent_unit = (line_height * 0.6).max(6.0);
    let lines = rows[..count]
        .iter()
        .map(|row| {
            let spaces = (((row.bounds.x - base) / indent_unit).round() as usize).min(16);
            format!("{}{}", " ".repeat(spaces), row.text)
        })
        .collect();
    Ok((OcrBlock::Code { lines }, count))
}

fn is_strong_code_line(line: &str) -> bool {
    let trimmed = line.trim();
    let prefixes = [
        "fn ",
        "pub fn ",
        "pub struct ",
        "struct ",
        "impl ",
        "let ",
        "const ",
        "func ",
        "class ",
        "def ",
        "import ",
        "from ",
        "return ",
        "export ",
        "#include",
        "async ",
        "if let ",
        "match ",
        "for ",
        "while ",
        "//",
        "/*",
    ];
    let tokens = ["->", "=>", "::", ");", "};", "()", "{", "}", "&&", "||", "=="];
    prefixes.iter().any(|p| trimmed.starts_with(p)) || tokens.iter().any(|t| trimmed.contains(t))
}

fn is_code_line(line: &str) -> bool {
    let trimmed = line.trim();
    !trimmed.is_empty()
        && (is_strong_code_line(trimmed)
            || matches!(trimmed, "{" | "}" | ");" | "}," | "});")
            || (trimmed.ends_with(',') && trimmed.contains(':'))
            || trimmed.ends_with(';'))
}

/// Items, and the lines they wrap onto, until something else starts.
fn list(rows: &[Row], line_height: f32) -> Option<(OcrBlock, usize)> {
    list_item(&rows[0].text)?;
    let base = rows[0].bounds.x;
    let indent_step = (line_height * 1.1).max(12.0);
    let mut items: Vec<OcrListItem> = Vec::new();
    let mut count = 0;
    while count < rows.len() {
        let row = &rows[count];
        let gap = count.checked_sub(1).map(|above| row.bounds.y - rows[above].bounds.bottom());
        if gap.is_some_and(|gap| gap > line_height * 2.2) {
            break;
        }
        if let Some((ordered, marker, text)) = list_item(&row.text) {
            let depth = (((row.bounds.x - base).max(0.0) / indent_step).floor() as u32).min(3);
            items.push(OcrListItem { depth, ordered, marker, text });
        } else {
            let wraps = gap.is_some_and(|gap| gap <= line_height * 0.9)
                && row.bounds.x >= base + line_height * 0.4;
            let Some(last) = items.last_mut().filter(|_| wraps) else { break };
            last.text.push('\n');
            last.text.push_str(&row.text);
        }
        count += 1;
    }
    Some((OcrBlock::List { items }, count))
}

/// Whether it is ordered, its marker as written, and its text.
fn list_item(line: &str) -> Option<(bool, String, String)> {
    let trimmed = line.trim();
    let item = |ordered: bool, marker: &str, rest: &str| {
        let text = rest.trim();
        (!text.is_empty()).then(|| (ordered, marker.to_owned(), text.to_owned()))
    };
    for bullet in ["• ", "· ", "▪ ", "◦ ", "‣ ", "- ", "* ", "– ", "— "] {
        if let Some(found) =
            trimmed.strip_prefix(bullet).and_then(|r| item(false, bullet.trim(), r))
        {
            return Some(found);
        }
    }
    for bullet in ['•', '▪', '◦', '‣'] {
        if let Some(found) =
            trimmed.strip_prefix(bullet).and_then(|r| item(false, &bullet.to_string(), r))
        {
            return Some(found);
        }
    }
    // "1. foo", "1) foo", "(1) foo".
    let opened = trimmed.starts_with('(');
    let number = if opened { &trimmed[1..] } else { trimmed };
    let digits = number.bytes().take_while(u8::is_ascii_digit).count();
    if !(1..=3).contains(&digits) {
        return None;
    }
    let after = &number[digits..];
    let closings: &[&str] = if opened { &[")"] } else { &[".", ")"] };
    closings.iter().find_map(|closing| {
        let rest = after.strip_prefix(closing)?.strip_prefix(' ')?;
        let marker_end = trimmed.len() - after.len() + closing.len();
        item(true, &trimmed[..marker_end], rest)
    })
}

/// One tall line that does not run on into another tall line.
fn heading(row: &Row, line_height: f32, next: Option<&Row>) -> Option<OcrBlock> {
    let ratio = row.bounds.height / line_height;
    if row.cells.len() != 1
        || row.text.chars().count() > 80
        || ratio < HEADING_RATIO
        || row.text.ends_with([',', '，', ';', '；'])
    {
        return None;
    }
    let runs_on = next.is_some_and(|next| {
        next.bounds.height / line_height >= HEADING_RATIO
            && next.bounds.y - row.bounds.bottom() <= row.bounds.height * 0.5
    });
    if runs_on {
        return None;
    }
    let text = row.text.clone();
    Some(if ratio >= TITLE_RATIO { OcrBlock::Title { text } } else { OcrBlock::Heading { text } })
}
