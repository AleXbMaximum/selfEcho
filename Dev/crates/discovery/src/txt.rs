//! The TXT record a device announces, and the instance name it announces under.

use selfecho_model::{entry::Platform, id::DeviceId};

/// What a peer's TXT record says about it. A record that does not say `v=1` and a valid `id` is
/// not a selfEcho device and yields no `Txt`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Txt {
    pub id: DeviceId,
    pub accepting: bool,
    /// `None` when the record does not say.
    pub platform: Option<Platform>,
}

/// The keys and values of the record, in the order they are announced.
///
/// `revision` differs for every record a registration announces. mDNSResponder reports a TXT
/// record to a resolve only when it enters the cache, and a record returning to a value that is
/// still cached (closing pairing soon after opening it) never does, so the peer would keep seeing
/// the open record. Readers ignore the key.
pub(crate) fn pairs(
    id: &DeviceId,
    platform: Platform,
    accepting: bool,
    revision: u32,
) -> Vec<(&'static str, String)> {
    let mut pairs = vec![
        ("v", "1".to_owned()),
        ("id", id.to_string()),
        ("os", platform.word().to_owned()),
        ("rev", revision.to_string()),
    ];
    if accepting {
        pairs.push(("open", "1".to_owned()));
    }
    pairs
}

/// DNS-SD TXT wire format (RFC 6763 §6): a sequence of strings, each preceded by its length byte.
#[cfg(any(target_os = "macos", target_os = "ios", test))]
pub(crate) fn encode(id: &DeviceId, platform: Platform, accepting: bool, revision: u32) -> Vec<u8> {
    let mut out = Vec::new();
    for (key, value) in pairs(id, platform, accepting, revision) {
        let entry = format!("{key}={value}");
        out.push(entry.len() as u8);
        out.extend_from_slice(entry.as_bytes());
    }
    out
}

#[cfg(any(target_os = "macos", target_os = "ios", test))]
pub(crate) fn parse(record: &[u8]) -> Option<Txt> {
    let mut entries = Vec::new();
    let mut rest = record;
    while let Some((&len, tail)) = rest.split_first() {
        entries.push(tail.get(..usize::from(len))?);
        rest = &tail[usize::from(len)..];
    }
    read(entries)
}

/// Reads the record's strings, each `key=value` or a bare `key`.
pub(crate) fn read<'a>(entries: impl IntoIterator<Item = &'a [u8]>) -> Option<Txt> {
    let mut version = None;
    let mut id = None;
    let mut open = None;
    let mut os = None;
    for entry in entries {
        let (key, value) = match entry.iter().position(|&b| b == b'=') {
            Some(at) => (&entry[..at], Some(&entry[at + 1..])),
            None => (entry, None),
        };
        // RFC 6763 §6.4: keys are case-insensitive, an empty key is ignored, and only the first
        // occurrence of a key counts.
        let slot = if key.eq_ignore_ascii_case(b"v") {
            &mut version
        } else if key.eq_ignore_ascii_case(b"id") {
            &mut id
        } else if key.eq_ignore_ascii_case(b"open") {
            &mut open
        } else if key.eq_ignore_ascii_case(b"os") {
            &mut os
        } else {
            continue;
        };
        if slot.is_none() {
            *slot = Some(value);
        }
    }
    if version != Some(Some(b"1".as_slice())) {
        return None;
    }
    let id = std::str::from_utf8(id??).ok()?.parse().ok()?;
    // A word this version cannot read is not a reason to miss the device.
    let platform = os.flatten().map(|word| match std::str::from_utf8(word) {
        Ok(word) => Platform::from_word(word),
        Err(_) => Platform::Other,
    });
    Some(Txt { id, accepting: open == Some(Some(b"1".as_slice())), platform })
}

/// A DNS label holds at most 63 bytes; the system refuses a longer instance name rather than
/// shortening it. A NUL cannot cross the C interface.
pub(crate) fn fit_name(name: &str) -> String {
    let clean: String = name.chars().filter(|&c| c != '\0').collect();
    let mut end = clean.len().min(63);
    while !clean.is_char_boundary(end) {
        end -= 1;
    }
    clean[..end].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(entries: &[&[u8]]) -> Vec<u8> {
        entries
            .iter()
            .flat_map(|e| std::iter::once(e.len() as u8).chain(e.iter().copied()))
            .collect()
    }

    #[test]
    fn announced_records_read_back() {
        let id = DeviceId([0x5a; 32]);
        for accepting in [false, true] {
            for platform in [Platform::Mac, Platform::Windows, Platform::Iphone] {
                assert_eq!(
                    parse(&encode(&id, platform, accepting, 7)),
                    Some(Txt { id, accepting, platform: Some(platform) }),
                    "{accepting} {platform:?}"
                );
            }
        }
    }

    #[test]
    fn records_are_read_strictly() {
        let id = DeviceId([0xc3; 32]);
        let hex = format!("id={id}");
        let upper = format!("ID={}", id.to_string().to_uppercase());
        let other = format!("id={}", DeviceId([1; 32]));
        let mut truncated = encode(&id, Platform::Mac, true, 0);
        truncated.pop();
        let long_value = format!("id={}", "a".repeat(250));
        let not_hex = format!("id={}", "z".repeat(64));
        let cases: Vec<(&str, Vec<u8>, Option<Txt>)> = vec![
            ("empty", vec![], None),
            ("empty TXT from the system", vec![0], None),
            ("no version", record(&[hex.as_bytes()]), None),
            ("other version", record(&[b"v=2", hex.as_bytes()]), None),
            ("version without value", record(&[b"v", hex.as_bytes()]), None),
            ("no id", record(&[b"v=1", b"open=1"]), None),
            ("id without value", record(&[b"v=1", b"id"]), None),
            ("short id", record(&[b"v=1", b"id=abcd"]), None),
            ("id not hex", record(&[b"v=1", not_hex.as_bytes()]), None),
            ("id not UTF-8", record(&[b"v=1", &[b'i', b'd', b'=', 0xff, 0xfe]]), None),
            ("oversized value", record(&[b"v=1", long_value.as_bytes()]), None),
            ("length runs past the end", truncated, None),
            ("length byte alone", vec![5], None),
            (
                "closed",
                record(&[b"v=1", hex.as_bytes()]),
                Some(Txt { id, accepting: false, platform: None }),
            ),
            (
                "open=0",
                record(&[b"v=1", hex.as_bytes(), b"open=0"]),
                Some(Txt { id, accepting: false, platform: None }),
            ),
            (
                "bare open",
                record(&[b"v=1", hex.as_bytes(), b"open"]),
                Some(Txt { id, accepting: false, platform: None }),
            ),
            (
                "keys ignore case",
                record(&[b"V=1", upper.as_bytes(), b"OPEN=1"]),
                Some(Txt { id, accepting: true, platform: None }),
            ),
            (
                "first key wins",
                record(&[b"v=1", hex.as_bytes(), other.as_bytes()]),
                Some(Txt { id, accepting: false, platform: None }),
            ),
            (
                "first open wins",
                record(&[b"v=1", hex.as_bytes(), b"open=0", b"open=1"]),
                Some(Txt { id, accepting: false, platform: None }),
            ),
            (
                "unknown and empty keys skipped",
                record(&[b"", b"=x", b"x=y", b"v=1", hex.as_bytes()]),
                Some(Txt { id, accepting: false, platform: None }),
            ),
            (
                "a platform",
                record(&[b"v=1", hex.as_bytes(), b"OS=windows"]),
                Some(Txt { id, accepting: false, platform: Some(Platform::Windows) }),
            ),
            (
                "a platform of a newer version",
                record(&[b"v=1", hex.as_bytes(), b"os=vision"]),
                Some(Txt { id, accepting: false, platform: Some(Platform::Other) }),
            ),
            (
                "a platform without a value",
                record(&[b"v=1", hex.as_bytes(), b"os"]),
                Some(Txt { id, accepting: false, platform: None }),
            ),
            (
                "value may hold '='",
                record(&[b"v=1", hex.as_bytes(), b"open=1=1"]),
                Some(Txt { id, accepting: false, platform: None }),
            ),
        ];
        for (label, bytes, expected) in cases {
            assert_eq!(parse(&bytes), expected, "{label}");
        }
    }

    #[test]
    fn names_fit_one_label() {
        let cases: Vec<(&str, String, String)> = vec![
            ("short", "Kitchen Mac".into(), "Kitchen Mac".into()),
            ("exactly 63", "a".repeat(63), "a".repeat(63)),
            ("ASCII cut", "a".repeat(80), "a".repeat(63)),
            ("cut before a split character", format!("{}é", "a".repeat(62)), "a".repeat(62)),
            ("multibyte cut", "猫".repeat(30), "猫".repeat(21)),
            ("NUL dropped", "a\0b".into(), "ab".into()),
            ("empty", String::new(), String::new()),
        ];
        for (label, name, expected) in cases {
            let fitted = fit_name(&name);
            assert!(fitted.len() <= 63, "{label}");
            assert_eq!(fitted, expected, "{label}");
        }
    }
}
