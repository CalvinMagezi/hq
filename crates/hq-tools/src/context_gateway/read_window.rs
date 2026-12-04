//! Reading one note a page at a time. `context_read` used to return a packet excerpt, a few
//! paragraphs of at most 1,200 characters, so a helper asked to critique a long note saw a
//! fraction of it and nothing said so. A read now returns a window of the note's own text, always
//! says how much of the note it covers, and says where the next window starts. The outline lets a
//! reader jump to the part it needs. This module is pure: it never touches the vault or a grant.

use serde::{Deserialize, Serialize};

/// A page when the caller names no size.
pub const READ_DEFAULT_CHARS: usize = 20_000;
/// The most one call may return, whatever the caller asks for.
pub const READ_MAX_CHARS: usize = 40_000;
const READ_MIN_CHARS: usize = 500;
/// A page ends on a line break when one sits within this many characters of its end.
const SNAP_BACK_CHARS: usize = 1_500;

/// One heading of the note: where its section starts and how long it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Heading {
    pub level: usize,
    pub title: String,
    /// Character offset of the heading line, usable as `offset` in the next read.
    pub offset: usize,
    /// Characters from this heading to the next one of the same or a higher level.
    pub chars: usize,
}

/// What one read covered, and how to get the rest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadWindow {
    pub total_chars: usize,
    /// First and one past the last character of the note this result holds.
    pub from: usize,
    pub to: usize,
    /// True only when this one result is the entire note.
    pub whole_note: bool,
    /// Where to read next, or `None` when nothing follows in the note (or the section).
    pub next_offset: Option<usize>,
    /// The heading this read was limited to, when it was.
    pub section: Option<String>,
    pub headings: Vec<Heading>,
    /// A sentence a reader cannot mistake: whether this is all of the note, and what to do next.
    pub notice: String,
}

pub struct Page {
    pub text: String,
    pub window: ReadWindow,
    /// Set when a `section` was asked for and no heading matched it.
    pub missing_section: Option<String>,
}

/// Headings outside fenced code, with character offsets and section lengths.
pub fn outline(content: &str) -> Vec<Heading> {
    let total = content.chars().count();
    let mut raw: Vec<(usize, String, usize)> = Vec::new();
    let mut offset = 0usize;
    let mut fence: Option<char> = None;
    for line in content.split_inclusive('\n') {
        let trimmed = line.trim_start();
        let marker = trimmed
            .chars()
            .next()
            .filter(|c| (*c == '`' || *c == '~') && trimmed.starts_with(&c.to_string().repeat(3)));
        match (fence, marker) {
            (None, Some(m)) => fence = Some(m),
            (Some(open), Some(m)) if open == m => fence = None,
            (None, None) => {
                let hashes = trimmed.chars().take_while(|c| *c == '#').count();
                if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with([' ', '\t']) {
                    let title = trimmed[hashes..]
                        .trim()
                        .trim_end_matches('#')
                        .trim()
                        .to_string();
                    if !title.is_empty() {
                        raw.push((hashes, title, offset));
                    }
                }
            }
            _ => {}
        }
        offset += line.chars().count();
    }
    raw.iter()
        .enumerate()
        .map(|(i, (level, title, start))| {
            let end = raw[i + 1..]
                .iter()
                .find(|(l, _, _)| l <= level)
                .map_or(total, |(_, _, o)| *o);
            Heading {
                level: *level,
                title: title.clone(),
                offset: *start,
                chars: end - start,
            }
        })
        .collect()
}

fn find_section<'a>(headings: &'a [Heading], wanted: &str) -> Option<&'a Heading> {
    let wanted = wanted.trim().trim_start_matches('#').trim().to_lowercase();
    if wanted.is_empty() {
        return None;
    }
    headings
        .iter()
        .find(|h| h.title.to_lowercase() == wanted)
        .or_else(|| {
            headings
                .iter()
                .find(|h| h.title.to_lowercase().contains(&wanted))
        })
}

/// One page of `content`: from `offset` (or the start of `section`), at most `max_chars`
/// characters, ending on a line break where one is near. Offsets count characters.
pub fn page(content: &str, section: Option<&str>, offset: usize, max_chars: usize) -> Page {
    let chars: Vec<char> = content.chars().collect();
    let total = chars.len();
    let headings = outline(content);
    let limit = max_chars.clamp(READ_MIN_CHARS, READ_MAX_CHARS);

    let (lo, hi, section_title) = match section.filter(|s| !s.trim().is_empty()) {
        None => (0, total, None),
        Some(wanted) => match find_section(&headings, wanted) {
            Some(h) => (h.offset, h.offset + h.chars, Some(h.title.clone())),
            None => {
                let notice = format!(
                    "NOTHING READ: no heading matches \"{}\". The note is {total} characters; its headings are listed, \
                     pick one of them or read by offset.",
                    wanted.trim()
                );
                return Page {
                    text: String::new(),
                    window: ReadWindow {
                        total_chars: total,
                        from: 0,
                        to: 0,
                        whole_note: false,
                        next_offset: (total > 0).then_some(0),
                        section: None,
                        headings,
                        notice,
                    },
                    missing_section: Some(wanted.trim().to_string()),
                };
            }
        },
    };

    let start = offset.clamp(lo, hi);
    let mut end = (start + limit).min(hi);
    if end < hi {
        let floor = end.saturating_sub(SNAP_BACK_CHARS).max(start + limit / 2);
        if let Some(i) = (floor..end).rev().find(|&i| chars[i] == '\n') {
            end = i + 1;
        }
    }
    let text: String = chars[start..end].iter().collect();
    let next_offset = (end < hi).then_some(end);
    let whole_note = start == 0 && end == total;
    let scope = match &section_title {
        Some(title) => format!("section \"{title}\" (characters {lo}-{hi} of {total})"),
        None => format!("the note ({total} characters)"),
    };
    let notice = if whole_note {
        format!("COMPLETE: this is the whole note, {total} characters.")
    } else if let Some(next) = next_offset {
        format!(
            "PARTIAL: characters {start}-{end} of {scope}. You have NOT seen the rest. Call context_read again with the \
             same id and offset={next}, and keep going until next_offset is null. If you cannot finish, say in your \
             task comment and in anything you write which parts you did not read."
        )
    } else if start == lo && section_title.is_some() {
        format!(
            "SECTION COMPLETE: all of {scope}. This is not the whole note; read other sections from the headings list."
        )
    } else if start > lo {
        format!(
            "LAST PAGE of {scope}: characters {start}-{end}, nothing follows. Characters {lo}-{start} are not in this \
             result; they count as read only if an earlier call returned them."
        )
    } else {
        format!("COMPLETE: all of {scope}.")
    };
    Page {
        text,
        window: ReadWindow {
            total_chars: total,
            from: start,
            to: end,
            whole_note,
            next_offset,
            section: section_title,
            headings,
            notice,
        },
        missing_section: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn long_note() -> String {
        let mut s = String::from("# Plan\n\nIntro line.\n\n## Steps\n\n");
        for i in 0..400 {
            s.push_str(&format!(
                "{i}. step number {i} with some words to fill space\n"
            ));
        }
        s.push_str("\n## Settled findings\n\nThe last section says zebra.\n");
        s
    }

    #[test]
    fn paging_by_next_offset_rebuilds_the_note_exactly() {
        let note = long_note();
        let mut got = String::new();
        let mut at = 0;
        let mut pages = 0;
        loop {
            let p = page(&note, None, at, 3_000);
            got.push_str(&p.text);
            pages += 1;
            assert!(p.window.total_chars == note.chars().count());
            match p.window.next_offset {
                Some(n) => {
                    assert!(n > at, "paging must advance");
                    assert!(p.window.notice.contains("PARTIAL"));
                    at = n;
                }
                None => break,
            }
        }
        assert!(pages > 3);
        assert_eq!(got, note);
    }

    #[test]
    fn a_short_note_comes_back_whole_and_says_so() {
        let p = page("# A\n\nsmall", None, 0, READ_DEFAULT_CHARS);
        assert_eq!(p.text, "# A\n\nsmall");
        assert!(p.window.whole_note);
        assert_eq!(p.window.next_offset, None);
        assert!(p.window.notice.starts_with("COMPLETE"));
    }

    #[test]
    fn a_partial_page_never_claims_to_be_complete() {
        let note = long_note();
        let p = page(&note, None, 0, 1_000);
        assert!(!p.window.whole_note);
        assert!(p.window.next_offset.is_some());
        assert!(p.window.notice.starts_with("PARTIAL"));
        assert!(p.window.notice.contains("NOT seen"));
        assert!(p.text.chars().count() <= 1_000);
    }

    #[test]
    fn the_last_page_says_nothing_follows_and_what_it_skipped() {
        let note = long_note();
        let total = note.chars().count();
        let p = page(&note, None, total - 100, 5_000);
        assert_eq!(p.window.next_offset, None);
        assert!(p.window.notice.starts_with("LAST PAGE"));
        assert!(!p.window.whole_note);
    }

    #[test]
    fn the_outline_lists_headings_with_offsets_and_skips_code_fences() {
        let note =
            "# Top\n\n```\n# not a heading\n```\n\n## Real\n\ntext\n\n### Deep\n\nx\n\n## Next\n";
        let o = outline(note);
        let titles: Vec<&str> = o.iter().map(|h| h.title.as_str()).collect();
        assert_eq!(titles, ["Top", "Real", "Deep", "Next"]);
        let real = &o[1];
        assert_eq!(
            note.chars().skip(real.offset).take(7).collect::<String>(),
            "## Real"
        );
        // A section runs to the next heading of the same or a higher level, so Real holds Deep.
        assert!(
            note.chars()
                .skip(real.offset)
                .take(real.chars)
                .collect::<String>()
                .contains("### Deep")
        );
        assert!(
            !note
                .chars()
                .skip(real.offset)
                .take(real.chars)
                .collect::<String>()
                .contains("## Next")
        );
    }

    #[test]
    fn a_section_read_stays_inside_the_section_and_says_it_is_not_the_whole_note() {
        let note = long_note();
        let p = page(&note, Some("settled findings"), 0, READ_DEFAULT_CHARS);
        assert!(p.text.starts_with("## Settled findings"));
        assert!(p.text.contains("zebra"));
        assert!(!p.text.contains("step number 3 "));
        assert!(!p.window.whole_note);
        assert_eq!(p.window.next_offset, None);
        assert!(p.window.notice.starts_with("SECTION COMPLETE"));
        assert!(p.window.notice.contains("not the whole note"));
    }

    #[test]
    fn a_section_longer_than_a_page_pages_inside_itself() {
        let note = long_note();
        let first = page(&note, Some("Steps"), 0, 2_000);
        let next = first.window.next_offset.expect("steps is longer than 2000");
        let second = page(&note, Some("Steps"), next, 2_000);
        assert!(second.window.from == next);
        assert!(!second.text.contains("Settled findings") || second.window.next_offset.is_none());
    }

    #[test]
    fn an_unknown_section_reads_nothing_and_lists_the_headings() {
        let p = page(&long_note(), Some("No such part"), 0, 1_000);
        assert!(p.text.is_empty());
        assert_eq!(p.missing_section.as_deref(), Some("No such part"));
        assert!(p.window.notice.starts_with("NOTHING READ"));
        assert_eq!(p.window.headings.len(), 3);
    }

    #[test]
    fn an_offset_past_the_end_returns_nothing_and_no_next_page() {
        let p = page("# A\n\nsmall", None, 9_999, 1_000);
        assert!(p.text.is_empty());
        assert_eq!(p.window.next_offset, None);
        assert!(!p.window.whole_note);
    }

    #[test]
    fn offsets_count_characters_not_bytes() {
        let note = format!("# Ünï\n\n{}", "é".repeat(5_000));
        let mut got = String::new();
        let mut at = 0;
        loop {
            let p = page(&note, None, at, 1_000);
            got.push_str(&p.text);
            match p.window.next_offset {
                Some(n) => at = n,
                None => break,
            }
        }
        assert_eq!(got, note);
    }

    #[test]
    fn a_page_size_is_clamped_to_the_cap() {
        let note = "x".repeat(READ_MAX_CHARS * 2);
        let p = page(&note, None, 0, usize::MAX);
        assert_eq!(p.text.chars().count(), READ_MAX_CHARS);
        let tiny = page(&note, None, 0, 1);
        assert_eq!(tiny.text.chars().count(), READ_MIN_CHARS);
    }
}
