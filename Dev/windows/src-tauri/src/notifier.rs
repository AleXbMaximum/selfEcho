//! Notifications for messages from the other devices while the window is not in front.

use crate::device::Place;
use selfecho_core::api::{Content, Message};
use tauri::AppHandle;
use tauri_plugin_notification::NotificationExt;

/// What the plugin calls a click on the notification itself rather than on one of its buttons.
const TAP: &str = "tap";

/// A click on a notification while it is on screen opens the chat. The plugin reports no click
/// once Windows has moved the notification to the notification center.
pub fn start(app: &AppHandle) -> Result<(), String> {
    let handle = app.clone();
    app.notification()
        .on_action(move |performed| {
            if performed.action_id() == TAP {
                crate::resident::go(&handle, Place::Chat);
            }
        })
        .map_err(|e| format!("Could not set up notifications: {e}"))
}

pub fn added(app: &AppHandle, messages: &[Message]) {
    if crate::resident::window_in_front(app) {
        return;
    }
    let Some((title, body)) = summary(messages) else { return };
    if let Err(text) = show(app, &title, &body) {
        crate::resident::problem(app, format!("Could not show a notification. {text}"));
    }
}

/// One notification per batch: a device that catches up after a while, or joins a group with a
/// history, brings many messages at once, and each notification holds a thread of the plugin's
/// until it is dismissed.
fn summary(messages: &[Message]) -> Option<(String, String)> {
    let others: Vec<&Message> = messages.iter().filter(|message| !message.is_mine).collect();
    match others.as_slice() {
        [] => None,
        [message] => Some((message.from_name.clone(), body(message))),
        several => {
            let mut names: Vec<&str> = Vec::new();
            for message in several {
                if !names.contains(&message.from_name.as_str()) {
                    names.push(&message.from_name);
                }
            }
            Some((names.join(", "), format!("{} new messages", several.len())))
        }
    }
}

pub fn show(app: &AppHandle, title: &str, body: &str) -> Result<(), String> {
    app.notification().builder().title(title).body(body).show().map_err(|e| e.to_string())
}

fn body(message: &Message) -> String {
    match &message.content {
        Content::Text { text } => text.clone(),
        Content::File { file } => match &file.image {
            Some(image) => match image.text.as_deref().map_or(0, line_count) {
                0 => "1 image".into(),
                1 => "1 image with 1 line of text".into(),
                lines => format!("1 image with {lines} lines of text"),
            },
            None => format!("{}, {}", file.name, size(file.size)),
        },
    }
}

/// Blank lines do not count, as with Swift's `split(whereSeparator: \.isNewline)`.
fn line_count(text: &str) -> usize {
    let newline = |c: char| {
        matches!(c, '\n' | '\r' | '\u{0B}' | '\u{0C}' | '\u{85}' | '\u{2028}' | '\u{2029}')
    };
    text.split(newline).filter(|line| !line.is_empty()).count()
}

/// Decimal units, as the Mac app's `Format.size`: "312 MB", "4.8 MB", "999 bytes".
fn size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return if bytes == 1 { "1 byte".into() } else { format!("{bytes} bytes") };
    }
    let mut unit = 0;
    let mut value = bytes as f64 / 1000.0;
    while value >= 999.5 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    let number = if value < 9.95 {
        let tenths = (value * 10.0).round() / 10.0;
        if tenths.fract() == 0.0 {
            format!("{tenths:.0}")
        } else {
            format!("{tenths:.1}")
        }
    } else {
        format!("{:.0}", value.round())
    };
    format!("{number} {}", UNITS[unit])
}

#[cfg(test)]
mod tests {
    use super::*;
    use selfecho_core::api::{FileCard, FileKind, Here, ImageInfo};

    fn file(name: &str, size: u64, image_text: Option<Option<&str>>) -> Content {
        Content::File {
            file: FileCard {
                hash: "h".into(),
                name: name.into(),
                size,
                kind: if image_text.is_some() { FileKind::Image } else { FileKind::Other },
                video: None,
                image: image_text.map(|text| ImageInfo {
                    width: 4,
                    height: 3,
                    preview: Vec::new(),
                    text: text.map(Into::into),
                    markdown: None,
                }),
                here: Here::Waiting,
                holders: Vec::new(),
                can_get: false,
            },
        }
    }

    fn message(from_name: &str, is_mine: bool, content: Content) -> Message {
        Message {
            id: "m".into(),
            from: "d".into(),
            from_name: from_name.into(),
            to: None,
            is_mine,
            at_ms: 0,
            content,
            kept: false,
            waiting_for: Vec::new(),
        }
    }

    #[test]
    fn one_notification_per_batch() {
        let text = |text: &str| Content::Text { text: text.into() };
        let cases = [
            ("only mine", vec![message("Mac", true, text("a"))], None),
            (
                "one from another device",
                vec![message("Mac", true, text("a")), message("iPhone", false, text("b"))],
                Some(("iPhone", "b")),
            ),
            (
                "a catch-up from two devices",
                vec![
                    message("iPhone", false, text("a")),
                    message("Lab PC", false, text("b")),
                    message("iPhone", false, text("c")),
                    message("Mac", true, text("d")),
                ],
                Some(("iPhone, Lab PC", "3 new messages")),
            ),
        ];
        for (label, messages, expected) in cases {
            let expected = expected.map(|(title, body)| (title.to_owned(), body.to_owned()));
            assert_eq!(summary(&messages), expected, "{label}");
        }
    }

    #[test]
    fn notification_bodies() {
        let cases = [
            ("text", Content::Text { text: "On my way".into() }, "On my way"),
            ("image", file("a.jpg", 10, Some(None)), "1 image"),
            ("image with no words", file("a.jpg", 10, Some(Some(""))), "1 image"),
            (
                "image, one line",
                file("a.jpg", 10, Some(Some("EXIT"))),
                "1 image with 1 line of text",
            ),
            (
                "image, blank lines skipped",
                file("a.jpg", 10, Some(Some("Total\r\n\r\n12.50\n"))),
                "1 image with 2 lines of text",
            ),
            ("file", file("report.pdf", 4_800_000, None), "report.pdf, 4.8 MB"),
        ];
        for (label, content, expected) in cases {
            assert_eq!(body(&message("iPhone", false, content)), expected, "{label}");
        }
    }

    #[test]
    fn sizes() {
        let cases = [
            (0, "0 bytes"),
            (1, "1 byte"),
            (999, "999 bytes"),
            (1000, "1 KB"),
            (1_440, "1.4 KB"),
            (9_949, "9.9 KB"),
            (9_950, "10 KB"),
            (999_499, "999 KB"),
            (999_500, "1 MB"),
            (312_000_000, "312 MB"),
            (8_200_000_000, "8.2 GB"),
            (5_000_000_000_000_000, "5000 TB"),
        ];
        for (bytes, expected) in cases {
            assert_eq!(size(bytes), expected, "{bytes} bytes");
        }
    }
}
