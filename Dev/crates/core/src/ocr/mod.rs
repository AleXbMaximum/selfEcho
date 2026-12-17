//! Recognized image text, read the same way on every platform: [`layout`] finds the blocks in
//! positioned lines, [`render`] writes blocks as plain text and Markdown. Pure, with no I/O.

mod layout;
mod render;

use crate::api::{OcrDocument, OcrInput};

pub(crate) fn read(input: OcrInput) -> OcrDocument {
    match input {
        OcrInput::Lines { lines } => render::document(&layout::blocks(&lines)),
        OcrInput::Blocks { blocks } => render::document(&blocks),
    }
}

/// Joins two pieces of a line, with no space between Chinese or Japanese characters.
fn join_inline(left: &str, right: &str) -> String {
    let (left, right) = (left.trim_end(), right.trim_start());
    match (left.chars().next_back(), right.chars().next()) {
        (None, _) => right.to_owned(),
        (_, None) => left.to_owned(),
        (Some(last), Some(first)) if is_cjk(last) && is_cjk(first) => format!("{left}{right}"),
        _ => format!("{left} {right}"),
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
    use crate::api::{OcrBox, OcrLine, OcrWord};

    fn line(text: &str, x: f32, y: f32, width: f32, height: f32) -> OcrLine {
        OcrLine { text: text.into(), bounds: OcrBox { x, y, width, height }, words: vec![] }
    }

    fn moved(lines: &[OcrLine], dx: f32, dy: f32) -> Vec<OcrLine> {
        let by = |b: OcrBox| OcrBox { x: b.x + dx, y: b.y + dy, ..b };
        lines
            .iter()
            .map(|l| OcrLine {
                text: l.text.clone(),
                bounds: by(l.bounds),
                words: l
                    .words
                    .iter()
                    .map(|w| OcrWord { text: w.text.clone(), bounds: by(w.bounds) })
                    .collect(),
            })
            .collect()
    }

    /// One line read from words, which run across two columns.
    fn worded(words: &[(&str, f32, f32)], y: f32, height: f32) -> OcrLine {
        let words: Vec<OcrWord> = words
            .iter()
            .map(|(text, x, width)| OcrWord {
                text: (*text).into(),
                bounds: OcrBox { x: *x, y, width: *width, height },
            })
            .collect();
        let (first, last) = (words[0].bounds, words[words.len() - 1].bounds);
        OcrLine {
            text: words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "),
            bounds: OcrBox { x: first.x, y, width: last.x + last.width - first.x, height },
            words,
        }
    }

    #[test]
    fn lines_read_as_text_and_markdown() {
        let document = vec![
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
        ];
        let document_markdown = "# Probe Calibration Summary\n\n\
             Verify zero-offset before running the 40 kHz sweep on the bench unit.\n\n\
             - Ambient temperature held at 23.5 C\n\
             - Gain locked to +12 dB\n\n\
             | Channel | Depth (mm) | Status |\n\
             | --- | --- | --- |\n\
             | CH-01 | 14.20 | PASS \\| OK |";
        let document_text = "Probe Calibration Summary\n\
             Verify zero-offset before running\n\
             the 40 kHz sweep on the bench unit.\n\
             • Ambient temperature held at 23.5 C\n\
             • Gain locked to +12 dB\n\
             Channel\tDepth (mm)\tStatus\n\
             CH-01\t14.20\tPASS | OK";
        let two_columns = vec![
            line("Two Column Field Notes", 20.0, 10.0, 560.0, 34.0),
            line("The left column opens the", 20.0, 60.0, 250.0, 18.0),
            line("Readings on the right side", 320.0, 60.0, 250.0, 18.0),
            line("report and keeps going here", 20.0, 84.0, 250.0, 18.0),
            line("continue with their own text", 320.0, 84.0, 250.0, 18.0),
            line("until its last line ends.", 20.0, 108.0, 230.0, 18.0),
            line("down to the bottom line.", 320.0, 108.0, 230.0, 18.0),
        ];
        let two_columns_markdown = "# Two Column Field Notes\n\n\
             The left column opens the report and keeps going here until its last line ends.\n\n\
             Readings on the right side continue with their own text down to the bottom line.";
        // Windows reads a row across both columns as one line; its words show where they part.
        let worded_columns = vec![
            worded(
                &[
                    ("The", 20.0, 30.0),
                    ("left", 56.0, 34.0),
                    ("column", 96.0, 60.0),
                    ("opens", 162.0, 50.0),
                    ("Readings", 320.0, 80.0),
                    ("on", 406.0, 20.0),
                    ("the", 432.0, 28.0),
                    ("right", 466.0, 44.0),
                ],
                60.0,
                18.0,
            ),
            worded(
                &[
                    ("report", 20.0, 56.0),
                    ("and", 82.0, 30.0),
                    ("keeps", 118.0, 50.0),
                    ("going.", 174.0, 54.0),
                    ("side", 320.0, 40.0),
                    ("continues", 366.0, 84.0),
                    ("on", 456.0, 20.0),
                    ("here.", 482.0, 44.0),
                ],
                84.0,
                18.0,
            ),
        ];
        let worded_markdown = "The left column opens report and keeps going.\n\n\
             Readings on the right side continues on here.";
        // Two columns of short lines whose rows line up cell for cell.
        let spec = vec![
            line("Operating temperature", 20.0, 10.0, 190.0, 18.0),
            line("-20 °C to 60 °C", 300.0, 10.0, 130.0, 18.0),
            line("Storage temperature", 20.0, 36.0, 172.0, 18.0),
            line("-40 °C to 85 °C", 300.0, 36.0, 130.0, 18.0),
            line("Supply voltage", 20.0, 62.0, 126.0, 18.0),
            line("3.3 V ± 5 %", 300.0, 62.0, 95.0, 18.0),
        ];
        let spec_markdown = "| Operating temperature | -20 °C to 60 °C |\n\
             | --- | --- |\n\
             | Storage temperature | -40 °C to 85 °C |\n\
             | Supply voltage | 3.3 V ± 5 % |";
        let spec_text = "Operating temperature\t-20 °C to 60 °C\n\
             Storage temperature\t-40 °C to 85 °C\n\
             Supply voltage\t3.3 V ± 5 %";
        let chat = vec![
            line("Are you coming to the lab today?", 20.0, 10.0, 260.0, 18.0),
            line("Yes, right after lunch", 330.0, 50.0, 180.0, 18.0),
            line("Great, please bring the probe", 20.0, 90.0, 240.0, 18.0),
            line("Sure, see you at two", 350.0, 130.0, 160.0, 18.0),
        ];
        let chat_markdown = "Are you coming to the lab today?\n\n\
             Yes, right after lunch\n\n\
             Great, please bring the probe\n\n\
             Sure, see you at two";
        let chat_text = "Are you coming to the lab today?\n\
             Yes, right after lunch\n\
             Great, please bring the probe\n\
             Sure, see you at two";
        let code = vec![
            line("pub fn set_image_ocr(id: EntryId) -> Result<()> {", 20.0, 10.0, 380.0, 16.0),
            line("let ok = true;", 40.0, 32.0, 120.0, 16.0),
            line("Ok(())", 40.0, 54.0, 60.0, 16.0),
            line("}", 20.0, 76.0, 12.0, 16.0),
        ];
        let code_markdown =
            "```\npub fn set_image_ocr(id: EntryId) -> Result<()> {\n  let ok = true;\n  Ok(())\n}\n```";
        let cjk = vec![
            line("这是一段中文截图识别测试", 20.0, 10.0, 260.0, 18.0),
            line("换行后不应该出现多余空格。", 20.0, 34.0, 240.0, 18.0),
        ];
        let damaged = vec![
            line("Kept", 20.0, 10.0, 60.0, 18.0),
            line("lost", f32::NAN, 40.0, 60.0, 18.0),
            line("lost", 20.0, 70.0, f32::INFINITY, 18.0),
            line("lost", 20.0, 100.0, 60.0, -18.0),
            line("   ", 20.0, 130.0, 60.0, 18.0),
        ];

        for (name, lines, markdown, text) in [
            ("document", document.clone(), document_markdown, Some(document_text)),
            (
                "document moved past the origin",
                moved(&document, -900.0, -700.0),
                document_markdown,
                Some(document_text),
            ),
            ("two columns", two_columns.clone(), two_columns_markdown, None),
            (
                "two columns moved past the origin",
                moved(&two_columns, -400.0, -50.0),
                two_columns_markdown,
                None,
            ),
            ("two columns in one line of words", worded_columns, worded_markdown, None),
            ("a table of two short columns", spec, spec_markdown, Some(spec_text)),
            ("chat bubbles on alternate sides", chat, chat_markdown, Some(chat_text)),
            ("code", code, code_markdown, None),
            (
                "cjk",
                cjk,
                "这是一段中文截图识别测试换行后不应该出现多余空格。",
                Some("这是一段中文截图识别测试\n换行后不应该出现多余空格。"),
            ),
            (
                "a single line",
                vec![line("Just one line", 5.0, 5.0, 90.0, 14.0)],
                "Just one line",
                Some("Just one line"),
            ),
            ("not a number or no size", damaged, "Kept", Some("Kept")),
            ("nothing", vec![], "", Some("")),
        ] {
            let read = read(OcrInput::Lines { lines });
            assert_eq!(read.markdown, markdown, "{name}");
            if let Some(text) = text {
                assert_eq!(read.text, text, "{name}");
            }
        }
    }
}
