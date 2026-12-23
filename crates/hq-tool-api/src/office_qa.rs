//! The receipt an office check leaves, and the question "was this note checked as it stands?".
//!
//! `office_check` looks at a sheet, document or deck the way a person would before sending it on
//! (formulas, layout, the pages themselves) and writes one small receipt per note under
//! `_data/office-qa/`. The receipt names the note's content hash, so it stops counting the moment
//! the note changes. Handing a task over for review asks [`unchecked`] about the office notes the
//! task wrote, which is how "exit code 0" stops being enough for an office deliverable.
//!
//! The receipts are derived data: losing them only means a note is checked again. They sit in
//! `_data`, which no agent file tool can write, so a receipt is never something a model typed.

use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::{Deserialize, Serialize};

/// Where receipts live, relative to the vault.
pub const DIR: &str = "_data/office-qa";

/// The check found nothing to fix.
pub const PASS: &str = "pass";
/// The check found faults the author should fix before the note goes on.
pub const FIX_FIRST: &str = "fix_first";
/// The check could not run (a page would not draw). It holds nothing back, and says so.
pub const UNAVAILABLE: &str = "unavailable";

/// What one check found, as kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Receipt {
    /// The note, vault-relative.
    pub note: String,
    /// [`content_hash`] of the note when it was checked.
    pub hash: String,
    /// [`PASS`], [`FIX_FIRST`] or [`UNAVAILABLE`].
    pub verdict: String,
    /// How many faults were found.
    pub issues: usize,
    /// How many page pictures came back with the check (what the model was shown).
    pub pictures_shown: usize,
    /// When, as an RFC 3339 time.
    pub checked_at: String,
}

/// A short stable hash of a note's text (FNV-1a, 64 bit). It only has to tell "changed" from "not
/// changed" and to survive a restart, so no cryptographic hash is needed.
pub fn content_hash(text: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

fn file_for(vault: &Path, note: &str) -> PathBuf {
    vault
        .join(DIR)
        .join(format!("{}.json", content_hash(&note.to_lowercase())))
}

/// Keeps `receipt`, replacing the note's earlier one.
pub fn write(vault: &Path, receipt: &Receipt) -> Result<()> {
    let file = file_for(vault, &receipt.note);
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    hq_core::fs_atomic::write_atomic(&file, &serde_json::to_vec(receipt)?)?;
    Ok(())
}

/// The receipt kept for `note`, if any.
pub fn read(vault: &Path, note: &str) -> Option<Receipt> {
    let bytes = std::fs::read(file_for(vault, note)).ok()?;
    let r: Receipt = serde_json::from_slice(&bytes).ok()?;
    // Two note names could in principle share a file name; the receipt says which it is for.
    r.note.eq_ignore_ascii_case(note).then_some(r)
}

/// The `suite_kind` of a note's text (`sheet`, `doc`, `slides`, `dashboard`), read from its
/// frontmatter, or `None` for a note that is not an office note.
pub fn office_kind(text: &str) -> Option<String> {
    let mut lines = text.lines();
    if lines.next()?.trim_end() != "---" {
        return None;
    }
    for line in lines {
        let line = line.trim_end();
        if line == "---" {
            break;
        }
        if let Some(rest) = line.strip_prefix("suite_kind:") {
            let kind = rest.trim().trim_matches(['"', '\'']).to_ascii_lowercase();
            return matches!(kind.as_str(), "sheet" | "doc" | "slides" | "dashboard")
                .then_some(kind);
        }
    }
    None
}

/// Why a note is not cleared to be handed over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hold {
    /// Never checked.
    Unchecked,
    /// Changed since the check.
    Changed,
    /// Checked, with faults left.
    Faults(usize),
}

/// One office note that is not cleared, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub note: String,
    pub kind: String,
    pub hold: Hold,
}

/// Of `notes` (vault-relative paths), the office notes that have no passing check for what they
/// say now. A note that is not an office note, or no longer exists, is not asked about.
pub fn unchecked<'a>(vault: &Path, notes: impl IntoIterator<Item = &'a str>) -> Vec<Held> {
    let mut seen = std::collections::BTreeSet::new();
    let mut held = Vec::new();
    for note in notes {
        if !note.ends_with(".md") || !seen.insert(note.to_ascii_lowercase()) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(vault.join(note)) else {
            continue;
        };
        let Some(kind) = office_kind(&text) else {
            continue;
        };
        let hold = match read(vault, note) {
            None => Some(Hold::Unchecked),
            Some(r) if r.hash != content_hash(&text) => Some(Hold::Changed),
            Some(r) if r.verdict == FIX_FIRST => Some(Hold::Faults(r.issues)),
            Some(_) => None,
        };
        if let Some(hold) = hold {
            held.push(Held {
                note: note.to_string(),
                kind,
                hold,
            });
        }
    }
    held
}

/// The sentence a refused handover carries: which notes, why, and what to do.
pub fn refusal(task_label: &str, held: &[Held]) -> String {
    let mut lines = Vec::new();
    for h in held.iter().take(5) {
        let why = match &h.hold {
            Hold::Unchecked => "was never checked".to_string(),
            Hold::Changed => "changed after its last check".to_string(),
            Hold::Faults(n) => format!(
                "still has {n} {} from its last check",
                if *n == 1 { "fault" } else { "faults" }
            ),
        };
        lines.push(format!("`{}` ({}) {why}", h.note, h.kind));
    }
    let more = held.len().saturating_sub(5);
    let tail = if more > 0 {
        format!(" and {more} more")
    } else {
        String::new()
    };
    format!(
        "{task_label} is not ready for review: {}{tail}. Call office_check on each note, fix what \
         it lists and look at the pages it returns, check again until it passes, then hand the \
         task over again. An office file is not done because it exported.",
        lines.join("; ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(v: &Path, rel: &str, kind: &str, body: &str) {
        let p = v.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(
            p,
            format!("---\ntitle: T\nsuite_kind: {kind}\n---\n\n{body}\n"),
        )
        .unwrap();
    }

    fn receipt(v: &Path, rel: &str, verdict: &str, issues: usize) {
        let text = std::fs::read_to_string(v.join(rel)).unwrap();
        write(
            v,
            &Receipt {
                note: rel.into(),
                hash: content_hash(&text),
                verdict: verdict.into(),
                issues,
                pictures_shown: 2,
                checked_at: "2026-12-15T05:00:00Z".into(),
            },
        )
        .unwrap();
    }

    #[test]
    fn the_hash_tells_changed_text_from_the_same_text() {
        assert_eq!(content_hash("a"), content_hash("a"));
        assert_ne!(content_hash("a"), content_hash("b"));
        assert_eq!(content_hash("").len(), 16);
    }

    #[test]
    fn only_an_office_note_is_an_office_note() {
        assert_eq!(
            office_kind("---\ntitle: x\nsuite_kind: slides\n---\n# a").as_deref(),
            Some("slides")
        );
        assert_eq!(
            office_kind("---\nsuite_kind: \"Sheet\"\n---\n").as_deref(),
            Some("sheet")
        );
        assert_eq!(office_kind("# no frontmatter\nsuite_kind: doc"), None);
        assert_eq!(office_kind("---\ntitle: x\n---\nsuite_kind: doc"), None);
        assert_eq!(office_kind("---\nsuite_kind: unknown\n---\n"), None);
    }

    #[test]
    fn a_note_is_cleared_only_by_a_passing_check_of_what_it_says_now() {
        let v = tempfile::tempdir().unwrap();
        note(v.path(), "Notebooks/Office/a.md", "doc", "one");
        note(v.path(), "Notebooks/Office/b.md", "sheet", "two");
        note(v.path(), "Notebooks/Office/c.md", "slides", "three");
        std::fs::write(v.path().join("Notebooks/plain.md"), "# just a note\n").unwrap();
        receipt(v.path(), "Notebooks/Office/a.md", PASS, 0);
        receipt(v.path(), "Notebooks/Office/b.md", FIX_FIRST, 3);
        let all = [
            "Notebooks/Office/a.md",
            "Notebooks/Office/b.md",
            "Notebooks/Office/c.md",
            "Notebooks/plain.md",
            "Notebooks/gone.md",
            "Notebooks/Office/a.md",
        ];
        let held = unchecked(v.path(), all);
        let by: Vec<(&str, &Hold)> = held.iter().map(|h| (h.note.as_str(), &h.hold)).collect();
        assert_eq!(
            by,
            vec![
                ("Notebooks/Office/b.md", &Hold::Faults(3)),
                ("Notebooks/Office/c.md", &Hold::Unchecked),
            ]
        );

        // An edit after the check voids it, even a passing one.
        std::fs::write(
            v.path().join("Notebooks/Office/a.md"),
            "---\nsuite_kind: doc\n---\nedited\n",
        )
        .unwrap();
        let held = unchecked(v.path(), ["Notebooks/Office/a.md"]);
        assert_eq!(held[0].hold, Hold::Changed);

        // A check that could not run holds nothing back.
        receipt(v.path(), "Notebooks/Office/a.md", UNAVAILABLE, 0);
        assert!(unchecked(v.path(), ["Notebooks/Office/a.md"]).is_empty());
    }

    #[test]
    fn the_refusal_names_the_notes_and_the_next_step() {
        let held = vec![
            Held {
                note: "Notebooks/Office/b.md".into(),
                kind: "sheet".into(),
                hold: Hold::Faults(2),
            },
            Held {
                note: "Notebooks/Office/c.md".into(),
                kind: "slides".into(),
                hold: Hold::Unchecked,
            },
        ];
        let text = refusal("TASK-7", &held);
        assert!(text.contains("TASK-7") && text.contains("b.md") && text.contains("2 fault"));
        assert!(text.contains("never checked") && text.contains("office_check"));
    }
}
