//! Writes blocks as plain text, a line for each row the image shows, and as GitHub-Flavored
//! Markdown, where the rows of a paragraph or list item make one line.

use super::join_inline;
use crate::api::{OcrBlock, OcrDocument, OcrListItem};

pub(super) fn document(blocks: &[OcrBlock]) -> OcrDocument {
    let (text, markdown): (Vec<String>, Vec<String>) = blocks.iter().filter_map(block).unzip();
    OcrDocument { text: text.join("\n"), markdown: markdown.join("\n\n") }
}

/// Plain text and Markdown, or nothing for a block without text.
fn block(block: &OcrBlock) -> Option<(String, String)> {
    match block {
        OcrBlock::Title { text } => heading("#", text),
        OcrBlock::Heading { text } => heading("##", text),
        OcrBlock::Paragraph { text } => {
            let rows = rows(text);
            (!rows.is_empty()).then(|| (rows.join("\n"), escape_block_start(&inline(text))))
        }
        OcrBlock::List { items } => list(items),
        OcrBlock::Table { rows } => table(rows),
        OcrBlock::Code { lines } => code(lines),
    }
}

fn rows(text: &str) -> Vec<&str> {
    text.lines().map(str::trim).filter(|row| !row.is_empty()).collect()
}

fn inline(text: &str) -> String {
    rows(text).into_iter().fold(String::new(), |joined, row| join_inline(&joined, row))
}

fn heading(level: &str, text: &str) -> Option<(String, String)> {
    let text = inline(text);
    if text.is_empty() {
        return None;
    }
    // Trailing hashes would close the heading and vanish.
    let kept = text.trim_end_matches('#');
    let markdown = if kept.len() < text.len() {
        format!("{level} {kept}\\{}", &text[kept.len()..])
    } else {
        format!("{level} {text}")
    };
    Some((text, markdown))
}

/// A nested item is indented to the text of its parent, which depends on the parent's marker.
fn list(items: &[OcrListItem]) -> Option<(String, String)> {
    let (mut text, mut markdown) = (Vec::new(), Vec::new());
    // Where the text of the item at each open depth starts.
    let mut text_columns: Vec<usize> = Vec::new();
    for item in items {
        let rows = rows(&item.text);
        if rows.is_empty() {
            continue;
        }
        let depth = (item.depth as usize).min(text_columns.len());
        text_columns.truncate(depth);
        let indent = text_columns.last().map_or(0, |column| *column);
        let marker = markdown_marker(item);
        let body = escape_block_start(&inline(&item.text));
        markdown.push(format!("{}{marker} {body}", " ".repeat(indent)));
        text_columns.push(indent + marker.len() + 1);
        let written = match item.marker.trim() {
            "" => marker.as_str(),
            written => written,
        };
        // Rows the item wraps onto start under its text.
        let lead = format!("{}{written} ", "  ".repeat(depth));
        let hanging = format!("\n{}", " ".repeat(lead.chars().count()));
        text.push(format!("{lead}{}", rows.join(&hanging)));
    }
    (!markdown.is_empty()).then(|| (text.join("\n"), markdown.join("\n")))
}

fn markdown_marker(item: &OcrListItem) -> String {
    if !item.ordered {
        return "-".to_owned();
    }
    let number: String = item
        .marker
        .trim()
        .trim_start_matches('(')
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    // Markdown allows at most nine digits.
    if (1..=9).contains(&number.len()) {
        format!("{number}.")
    } else {
        "1.".to_owned()
    }
}

fn table(rows: &[Vec<String>]) -> Option<(String, String)> {
    let rows: Vec<Vec<String>> = rows
        .iter()
        .map(|row| row.iter().map(|cell| inline(cell)).collect::<Vec<_>>())
        .filter(|row| row.iter().any(|cell| !cell.is_empty()))
        .collect();
    let width = rows.iter().map(Vec::len).max()?;
    let text = rows.iter().map(|row| padded(row, width).collect::<Vec<_>>().join("\t"));
    let markdown_row = |row: &Vec<String>| {
        let escaped: Vec<String> =
            padded(row, width).map(|cell| cell.replace('|', "\\|")).collect();
        format!("| {} |", escaped.join(" | "))
    };
    let mut markdown =
        vec![markdown_row(&rows[0]), format!("| {} |", vec!["---"; width].join(" | "))];
    markdown.extend(rows[1..].iter().map(markdown_row));
    Some((text.collect::<Vec<_>>().join("\n"), markdown.join("\n")))
}

fn padded(row: &[String], width: usize) -> impl Iterator<Item = &str> {
    (0..width).map(move |i| row.get(i).map_or("", String::as_str))
}

fn code(lines: &[String]) -> Option<(String, String)> {
    let lines: Vec<&str> = lines.iter().flat_map(|l| l.lines()).map(str::trim_end).collect();
    let first = lines.iter().position(|l| !l.is_empty())?;
    let last = lines.iter().rposition(|l| !l.is_empty())?;
    let lines = &lines[first..=last];
    // A fence ends only at a run of backticks at least as long as the one that opened it.
    let longest = lines.iter().map(|l| longest_run(l, '`')).fold(0, usize::max);
    let fence = "`".repeat((longest + 1).max(3));
    let text = lines.join("\n");
    Some((text.clone(), format!("{fence}\n{text}\n{fence}")))
}

fn longest_run(text: &str, of: char) -> usize {
    text.split(|c| c != of).map(str::len).max().unwrap_or(0)
}

/// Text that starts the way a heading, quote, fence, rule, list item or HTML does would turn into
/// one at the start of a paragraph or list item.
fn escape_block_start(text: &str) -> String {
    let marks: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let rule = marks.len() >= 3 && ['-', '*', '_'].iter().any(|m| marks.chars().all(|c| c == *m));
    let bullet = ["-", "*", "+"].iter().any(|b| text == *b || text.starts_with(&format!("{b} ")));
    if rule
        || bullet
        || text.starts_with(['#', '>', '<'])
        || text.starts_with("```")
        || text.starts_with("~~~")
    {
        return format!("\\{text}");
    }
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    let after = &text[digits..];
    let numbered = (1..=9).contains(&digits)
        && [".", ")"].iter().any(|c| after == *c || after.starts_with(&format!("{c} ")));
    if numbered {
        return format!("{}\\{after}", &text[..digits]);
    }
    text.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(depth: u32, ordered: bool, marker: &str, text: &str) -> OcrListItem {
        OcrListItem { depth, ordered, marker: marker.into(), text: text.into() }
    }

    fn paragraph(text: &str) -> OcrBlock {
        OcrBlock::Paragraph { text: text.into() }
    }

    #[test]
    fn blocks_write_as_text_and_markdown() {
        for (name, blocks, markdown, text) in [
            (
                "paragraphs that start like other blocks",
                vec![
                    paragraph("# not a heading"),
                    paragraph("> not a quote"),
                    paragraph("- - -"),
                    paragraph("___"),
                    paragraph("1. not a list"),
                    paragraph("2)"),
                    paragraph("- not a bullet"),
                    paragraph("```not code"),
                    paragraph("<div>"),
                    paragraph("-5 degrees, 12.5 kHz"),
                ],
                "\\# not a heading\n\n\\> not a quote\n\n\\- - -\n\n\\___\n\n1\\. not a list\n\n\
                 2\\)\n\n\\- not a bullet\n\n\\```not code\n\n\\<div>\n\n-5 degrees, 12.5 kHz",
                "# not a heading\n> not a quote\n- - -\n___\n1. not a list\n2)\n- not a bullet\n\
                 ```not code\n<div>\n-5 degrees, 12.5 kHz",
            ),
            (
                "headings, wrapped text and CJK",
                vec![
                    OcrBlock::Title { text: "Issue #".into() },
                    OcrBlock::Heading { text: "C#".into() },
                    paragraph("one\n  two\n"),
                    paragraph("第一行\n第二行"),
                ],
                "# Issue \\#\n\n## C\\#\n\none two\n\n第一行第二行",
                "Issue #\nC#\none\ntwo\n第一行\n第二行",
            ),
            (
                "nested lists",
                vec![OcrBlock::List {
                    items: vec![
                        item(0, true, "1.", "First\nwrapped"),
                        item(1, false, "•", "under an ordered item"),
                        item(2, true, "(12)", "deeper"),
                        item(0, true, "10.", "Tenth"),
                        item(3, false, "", "never more than one level down"),
                        item(0, false, "-", "# hash"),
                        item(0, true, "a.", "no number"),
                        item(0, false, "•", " "),
                    ],
                }],
                "1. First wrapped\n   - under an ordered item\n     12. deeper\n10. Tenth\n    - never \
                 more than one level down\n- \\# hash\n1. no number",
                "1. First\n   wrapped\n  • under an ordered item\n    (12) deeper\n10. Tenth\n  - never \
                 more than one level down\n- # hash\na. no number",
            ),
            (
                "a ragged table",
                vec![OcrBlock::Table {
                    rows: vec![
                        vec!["Name".into(), "a|b".into()],
                        vec![String::new(), " ".into()],
                        vec!["only".into()],
                    ],
                }],
                "| Name | a\\|b |\n| --- | --- |\n| only |  |",
                "Name\ta|b\nonly\t",
            ),
            (
                "code holding a fence",
                vec![OcrBlock::Code {
                    lines: vec![String::new(), "let s = \"```\";".into(), "  x  ".into(), " ".into()],
                }],
                "````\nlet s = \"```\";\n  x\n````",
                "let s = \"```\";\n  x",
            ),
            (
                "blocks without text",
                vec![
                    paragraph(" \n "),
                    OcrBlock::Title { text: String::new() },
                    OcrBlock::List { items: vec![] },
                    OcrBlock::Table { rows: vec![vec![String::new()]] },
                    OcrBlock::Code { lines: vec![" ".into()] },
                ],
                "",
                "",
            ),
        ] {
            let written = document(&blocks);
            assert_eq!(written.markdown, markdown, "{name}");
            assert_eq!(written.text, text, "{name}");
        }
    }
}
