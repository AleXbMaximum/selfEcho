//! Names that arrive from other devices.

use unicode_normalization::UnicodeNormalization;

/// Longest name `safe_name` returns. The real limit is 255 bytes (APFS, NTFS in UTF-16 units,
/// ext4); the rest is room for " (12345)" and a prefix.
const MAX_BYTES: usize = 240;
const FILESYSTEM_MAX_BYTES: usize = 255;
/// A longer "extension" is part of the name, not a type worth preserving through truncation.
const MAX_EXTENSION_BYTES: usize = 16;
const COMPRESSORS: [&str; 9] = ["gz", "bz2", "xz", "zst", "lz", "lz4", "z", "br", "sz"];

/// A name safe to create on every platform selfEcho runs on, whatever the sender wrote: one path
/// component, no separators or control characters, no Windows device name or trailing dot, not
/// hidden, and short enough to leave room for a " (2)". Keeps the extension and any Unicode.
pub fn safe_name(sent: &str) -> String {
    let normalized: String = sent.nfc().collect();
    // Both separators on every platform: a name from Windows is a path on a Mac and vice versa.
    let last = normalized
        .rsplit(['/', '\\'])
        .find(|part| !part.trim_matches(is_dropped_edge).is_empty())
        .unwrap_or("");

    let cleaned: String = last
        .chars()
        .filter(|c| !is_invisible_format(*c))
        .map(|c| if is_forbidden(c) { '_' } else { c })
        .nfc()
        .collect();
    let mut name = cleaned.trim_matches(is_dropped_edge).to_owned();

    truncate_keeping_extension(&mut name);
    let trimmed = name.trim_matches(is_dropped_edge);
    let mut name = if trimmed.is_empty() { "file".to_owned() } else { trimmed.to_owned() };

    if is_device_name(&name) {
        name.insert(0, '_');
    }
    name
}

/// `photo.png` -> `photo (2).png`; `archive.tar.gz` -> `archive (2).tar.gz`.
pub fn numbered(name: &str, n: u32) -> String {
    let (stem, ext) = split_extension(name);
    let suffix = format!(" ({n})");
    let room = FILESYSTEM_MAX_BYTES.saturating_sub(suffix.len() + ext.len());
    format!("{}{suffix}{ext}", &stem[..floor_boundary(stem, room)])
}

fn is_dropped_edge(c: char) -> bool {
    c == '.' || c.is_whitespace()
}

fn is_forbidden(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '<' | '>' | ':' | '"' | '|' | '?' | '*' | '/' | '\\' | '\u{2028}' | '\u{2029}'
        )
}

/// Characters that draw nothing or reorder what is drawn, so they can disguise an extension
/// ("photo\u{202E}gpj.exe" shows as "photoexe.jpg").
fn is_invisible_format(c: char) -> bool {
    matches!(c,
        '\u{00AD}' | '\u{061C}' | '\u{180E}'
        | '\u{200B}'..='\u{200F}'
        | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{206F}'
        | '\u{FEFF}' | '\u{FFF9}'..='\u{FFFB}'
        | '\u{E0000}'..='\u{E007F}')
}

/// Windows resolves `CON`, `con.txt` and `CON .txt` alike to the device, and `COM¹` as well as
/// `COM1`.
fn is_device_name(name: &str) -> bool {
    let stem = name.split_once('.').map_or(name, |(stem, _)| stem).trim_end();
    let upper = stem.to_uppercase();
    if matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$") {
        return true;
    }
    ["COM", "LPT"].iter().any(|prefix| {
        upper.strip_prefix(prefix).is_some_and(|rest| {
            let mut chars = rest.chars();
            matches!(
                (chars.next(), chars.next()),
                (Some('0'..='9' | '\u{B9}' | '\u{B2}' | '\u{B3}'), None)
            )
        })
    })
}

fn floor_boundary(s: &str, mut at: usize) -> usize {
    if at >= s.len() {
        return s.len();
    }
    while !s.is_char_boundary(at) {
        at -= 1;
    }
    at
}

fn truncate_keeping_extension(name: &mut String) {
    if name.len() <= MAX_BYTES {
        return;
    }
    let (stem, ext) = split_extension(name);
    let ext_len = ext.len();
    let keep = floor_boundary(stem, MAX_BYTES - ext_len);
    let truncated = format!("{}{}", &stem[..keep], &name[stem.len()..]);
    *name = truncated;
}

/// Splits at the extension, keeping `.tar.gz`-style pairs together. A name without a usable
/// extension has an empty second half.
fn split_extension(name: &str) -> (&str, &str) {
    let Some(dot) = name.rfind('.').filter(|&d| d > 0) else {
        return (name, "");
    };
    let (stem, ext) = name.split_at(dot);
    if ext.len() > MAX_EXTENSION_BYTES {
        return (name, "");
    }
    let is_compressor = COMPRESSORS.iter().any(|c| ext[1..].eq_ignore_ascii_case(c));
    if is_compressor && stem.len() > 4 {
        let tar_at = stem.len() - 4;
        if stem.is_char_boundary(tar_at) && stem[tar_at..].eq_ignore_ascii_case(".tar") {
            return (&name[..tar_at], &name[tar_at..]);
        }
    }
    (stem, ext)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_name_cases() {
        let long = "a".repeat(400);
        let long_ext = format!("{}.png", "é".repeat(300));
        let cases: Vec<(&str, &str)> = vec![
            ("photo.png", "photo.png"),
            ("../../x", "x"),
            ("/etc/passwd", "passwd"),
            ("C:\\x", "x"),
            ("C:\\Users\\me\\x.txt", "x.txt"),
            ("a/b\\c.txt", "c.txt"),
            ("dir/", "dir"),
            ("..", "file"),
            (".", "file"),
            ("....", "file"),
            ("", "file"),
            ("   ", "file"),
            ("../", "file"),
            ("a\0b.txt", "a_b.txt"),
            ("a\u{7}b\u{1b}c", "a_b_c"),
            ("a\u{85}b", "a_b"),
            ("photo\u{202E}gpj.exe", "photogpj.exe"),
            ("a\u{200B}b\u{2066}c\u{FEFF}", "abc"),
            ("CON", "_CON"),
            ("con", "_con"),
            ("nul.txt", "_nul.txt"),
            ("COM1", "_COM1"),
            ("lpt9.tar.gz", "_lpt9.tar.gz"),
            ("COM\u{B9}.txt", "_COM\u{B9}.txt"),
            ("LPT\u{B3}", "_LPT\u{B3}"),
            ("CON .txt", "_CON .txt"),
            ("CONIN$", "_CONIN$"),
            ("COM10", "COM10"),
            ("CONSOLE", "CONSOLE"),
            ("report.", "report"),
            ("report. . .", "report"),
            ("report  ", "report"),
            (".bashrc", "bashrc"),
            ("...hidden", "hidden"),
            (".selfecho", "selfecho"),
            ("/.selfecho/", "selfecho"),
            ("a:b.txt", "a_b.txt"),
            ("what?*<>|\".txt", "what______.txt"),
            ("e\u{301}.txt", "\u{e9}.txt"),
            ("\u{e9}.txt", "\u{e9}.txt"),
            ("照片 2026.jpg", "照片 2026.jpg"),
            ("a\u{2028}b", "a_b"),
        ];
        for (sent, want) in cases {
            assert_eq!(safe_name(sent), want, "{sent:?}");
            assert_eq!(safe_name(want), want, "idempotent: {want:?}");
        }

        let out = safe_name(&long);
        assert_eq!(out.len(), MAX_BYTES);
        let out = safe_name(&format!("{long}.tar.gz"));
        assert_eq!(out.len(), MAX_BYTES);
        assert!(out.ends_with(".tar.gz"));
        let out = safe_name(&long_ext);
        assert!(out.len() <= MAX_BYTES && out.ends_with(".png"), "{out:?}");
        let out = safe_name(&format!("a.{}", "b".repeat(300)));
        assert!(out.len() <= MAX_BYTES);
        let out = safe_name(&format!("{}\u{e9}.txt", "a".repeat(MAX_BYTES - 6)));
        assert!(out.len() <= MAX_BYTES && out.ends_with(".txt"), "split inside a char: {out:?}");
        assert!(safe_name(&format!("{} .{}", "a".repeat(238), "b".repeat(30))).len() <= MAX_BYTES);
    }

    #[test]
    fn numbered_cases() {
        let cases = [
            ("photo.png", 2, "photo (2).png"),
            ("archive.tar.gz", 3, "archive (3).tar.gz"),
            ("ARCHIVE.TAR.GZ", 2, "ARCHIVE (2).TAR.GZ"),
            ("noext", 2, "noext (2)"),
            ("a.b.c", 2, "a.b (2).c"),
            ("data.gz", 2, "data (2).gz"),
            (".tar.gz", 2, ".tar (2).gz"),
        ];
        for (name, n, want) in cases {
            assert_eq!(numbered(name, n), want, "{name}");
        }
        let long = safe_name(&"x".repeat(1000));
        assert!(numbered(&long, u32::MAX).len() <= 255);
    }
}
