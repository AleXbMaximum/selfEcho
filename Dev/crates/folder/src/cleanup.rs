//! Which files are due for cleanup. A pure function: the engine supplies the facts and acts on
//! the answer.

use selfecho_model::id::FileHash;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Policy {
    /// `None` never removes a file for its age.
    pub max_age_ms: Option<u64>,
    /// `None` puts no limit on the folder.
    pub max_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub hash: FileHash,
    pub size: u64,
    pub stored_ms: u64,
    /// The user marked it, or it is the last copy on a device that must not drop those. Counts
    /// toward the size, is never chosen.
    pub protected: bool,
}

/// The files to remove, oldest first: everything past its age, then the oldest of the rest until
/// the folder fits. The newest file always stays, because it is the one just received.
pub fn due(files: &[Candidate], policy: Policy, now_ms: u64) -> Vec<FileHash> {
    let mut order: Vec<&Candidate> = files.iter().collect();
    order.sort_by_key(|c| (c.stored_ms, c.hash));
    let newest = order.len().checked_sub(1);

    let mut chosen = vec![false; order.len()];
    let mut kept_bytes = 0u64;
    for (i, file) in order.iter().enumerate() {
        let eligible = !file.protected && Some(i) != newest;
        // A stored_ms ahead of now (clock moved back) is age zero, not a huge wrapped age.
        let too_old =
            policy.max_age_ms.is_some_and(|max| now_ms.saturating_sub(file.stored_ms) >= max);
        if eligible && too_old {
            chosen[i] = true;
        } else {
            kept_bytes = kept_bytes.saturating_add(file.size);
        }
    }

    if let Some(limit) = policy.max_bytes {
        for (i, file) in order.iter().enumerate() {
            if kept_bytes <= limit {
                break;
            }
            if !chosen[i] && !file.protected && Some(i) != newest {
                chosen[i] = true;
                kept_bytes -= file.size;
            }
        }
    }

    order.iter().zip(chosen).filter(|(_, c)| *c).map(|(f, _)| f.hash).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(n: u8, size: u64, stored_ms: u64, protected: bool) -> Candidate {
        Candidate { hash: FileHash([n; 32]), size, stored_ms, protected }
    }

    fn h(n: u8) -> FileHash {
        FileHash([n; 32])
    }

    const NO_AGE: Option<u64> = None;
    const DAY: u64 = 86_400_000;

    #[test]
    fn due_cases() {
        let policy = |max_age_ms, max_bytes| Policy { max_age_ms, max_bytes };
        struct Case {
            label: &'static str,
            files: Vec<Candidate>,
            policy: Policy,
            now: u64,
            want: Vec<FileHash>,
        }
        let cases = vec![
            Case {
                label: "empty",
                files: vec![],
                policy: policy(Some(1), Some(0)),
                now: 10,
                want: vec![],
            },
            Case {
                label: "no limits removes nothing",
                files: vec![file(1, 5, 0, false), file(2, 5, 1, false)],
                policy: policy(NO_AGE, None),
                now: 100 * DAY,
                want: vec![],
            },
            Case {
                label: "age removes old files but the newest stays",
                files: vec![file(1, 5, 0, false), file(2, 5, 1, false), file(3, 5, 2, false)],
                policy: policy(Some(30 * DAY), None),
                now: 90 * DAY,
                want: vec![h(1), h(2)],
            },
            Case {
                label: "age boundary is inclusive",
                files: vec![file(1, 1, 0, false), file(2, 1, DAY, false)],
                policy: policy(Some(DAY), None),
                now: DAY,
                want: vec![h(1)],
            },
            Case {
                label: "just under the age stays",
                files: vec![file(1, 1, 1, false), file(2, 1, DAY, false)],
                policy: policy(Some(DAY), None),
                now: DAY,
                want: vec![],
            },
            Case {
                label: "future stored_ms is age zero",
                files: vec![file(1, 1, 5000, false), file(2, 1, 6000, false)],
                policy: policy(Some(1), None),
                now: 100,
                want: vec![],
            },
            Case {
                label: "protected is never chosen by age",
                files: vec![file(1, 1, 0, true), file(2, 1, 1, false), file(3, 1, 2, false)],
                policy: policy(Some(10), None),
                now: 1000,
                want: vec![h(2)],
            },
            Case {
                label: "size cap drops oldest first until it fits",
                files: vec![file(3, 10, 3, false), file(1, 10, 1, false), file(2, 10, 2, false)],
                policy: policy(NO_AGE, Some(15)),
                now: 10,
                want: vec![h(1), h(2)],
            },
            Case {
                label: "size cap stops as soon as it fits",
                files: vec![file(1, 10, 1, false), file(2, 10, 2, false), file(3, 10, 3, false)],
                policy: policy(NO_AGE, Some(20)),
                now: 10,
                want: vec![h(1)],
            },
            Case {
                label: "protected counts toward size and is skipped",
                files: vec![file(1, 10, 1, true), file(2, 10, 2, false), file(3, 10, 3, false)],
                policy: policy(NO_AGE, Some(10)),
                now: 10,
                want: vec![h(2)],
            },
            Case {
                label: "newest is kept even when it alone exceeds the cap",
                files: vec![file(1, 10, 1, false), file(2, 100, 2, false)],
                policy: policy(NO_AGE, Some(5)),
                now: 10,
                want: vec![h(1)],
            },
            Case {
                label: "newest protected file still shields the older ones' count",
                files: vec![file(1, 10, 1, false), file(2, 10, 2, true)],
                policy: policy(NO_AGE, Some(10)),
                now: 10,
                want: vec![h(1)],
            },
            Case {
                label: "age-removed files free space before the cap",
                files: vec![file(1, 10, 0, false), file(2, 10, 50, false), file(3, 10, 60, false)],
                policy: policy(Some(100), Some(20)),
                now: 120,
                want: vec![h(1)],
            },
            Case {
                label: "equal stored_ms orders by hash; the larger hash is newest",
                files: vec![file(9, 1, 5, false), file(2, 1, 5, false), file(4, 1, 5, false)],
                policy: policy(Some(0), None),
                now: 5,
                want: vec![h(2), h(4)],
            },
            Case {
                label: "single file is never chosen",
                files: vec![file(1, 100, 0, false)],
                policy: policy(Some(0), Some(0)),
                now: 1000,
                want: vec![],
            },
        ];
        for c in cases {
            assert_eq!(due(&c.files, c.policy, c.now), c.want, "{}", c.label);
        }
    }
}
