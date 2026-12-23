//! The open matters note (`docs/plans/one-assistant.md`, Phase 1): one vault note listing what the
//! owner asked for that is neither done nor dropped, so a long single chat still has a place that
//! answers "what was I waiting on?".
//!
//! It costs no model call. Every fold summary already carries an `Open objectives:` section
//! (`rules::TIER1_RULES`), and a tier-2 distill keeps only the entries no later summary marks done.
//! After a fold, the note is rewritten from the active blocks of the owner's own chats. A tainted
//! block (it summarizes words from someone other than the owner) and a Private chat never feed it,
//! and off-the-record messages never reach a summary in the first place.
//!
//! Known limit: a tier-1 block lists what was open at its own end, and a later tier-1 block cannot
//! close an item from an earlier one. An item done later stays on the list until a distill drops
//! it. The note says so, and every line links the message that asked.

use std::path::Path;

use anyhow::Result;
use hq_db::Database;
use hq_db::thread_folds::{self, Fold};

use super::model_text;

/// Where the note lives, relative to the vault.
pub const NOTE_PATH: &str = "Notebooks/Open matters.md";

/// Where personal and health matters go instead, marked private so nothing from it reaches a
/// draft for someone else.
pub const PRIVATE_NOTE_PATH: &str = "Notebooks/Open matters private.md";

/// Words that make a matter personal, beside what [`hq_core::sensitive`] already holds back.
const PERSONAL_WORDS: &[&str] = &[
    "family",
    "wife",
    "husband",
    "mum",
    "mom",
    "mother",
    "father",
    "dad",
    "sister",
    "brother",
    "son",
    "daughter",
    "children",
    "kids",
    "baby",
    "aunt",
    "uncle",
    "cousin",
    "grandmother",
    "grandfather",
    "doctor",
    "hospital",
    "clinic",
    "surgery",
    "treatment",
    "prescription",
    "medicine",
    "sickle",
];

/// Whether a matter is about the owner's family or health rather than their work.
fn is_personal(text: &str) -> bool {
    hq_core::sensitive::is_sensitive_for_memory(text)
        || text
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| PERSONAL_WORDS.contains(&w))
}

/// At most this many entries, newest blocks first, so the note stays short on a phone.
const MAX_ITEMS: usize = 30;

/// An entry longer than this is cut: the rules ask for one line each.
const MAX_ITEM_CHARS: usize = 240;

/// One open matter: what was asked, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Matter {
    pub text: String,
    /// The `m:` ref of the message that asked, when the summary gave one.
    pub message_ref: Option<String>,
    pub thread_id: String,
    pub thread_title: String,
    /// The day the block's period ends, `YYYY-MM-DD`, when it says.
    pub as_of: String,
}

/// The `Open objectives:` entries of one summary. Accepts both shapes a model writes: one entry on
/// each heading line (repeated per entry), or a bullet list under an empty heading. Stops at a blank line or the next heading.
pub fn open_objectives(summary: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_section = false;
    let mut at_heading = false;
    for line in summary.lines() {
        if let Some(rest) = model_text::after_label(line, "Open objectives") {
            // One entry on the heading line is the whole section; an empty heading opens a list.
            in_section = rest.is_empty();
            at_heading = in_section;
            push_item(&mut out, rest);
            continue;
        }
        // A blank line between the heading and its list is not the end of the list.
        if !in_section || (at_heading && line.trim().is_empty()) {
            continue;
        }
        at_heading = false;
        match model_text::bullet(line) {
            Some(item) => push_item(&mut out, item),
            None => in_section = false,
        }
    }
    out
}

fn push_item(out: &mut Vec<String>, raw: &str) {
    let item = raw.trim().trim_end_matches('.').trim();
    let lower = item.to_ascii_lowercase();
    if item.is_empty() || lower == "none" || lower == "n/a" {
        return;
    }
    let item: String = item.chars().take(MAX_ITEM_CHARS).collect();
    if !out.contains(&item) {
        out.push(item);
    }
}

/// The `m:` ref an entry ends with, as `(m:1a2b3c4d)`.
fn trailing_ref(item: &str) -> (String, Option<String>) {
    if let Some(open) = item.rfind("(m:")
        && let Some(close) = item[open..].find(')')
    {
        let reference = item[open + 1..open + close].trim().to_string();
        let mut text = format!("{}{}", &item[..open], &item[open + close + 1..]);
        text = text
            .trim()
            .trim_end_matches([',', ';', '.'])
            .trim()
            .to_string();
        if reference.len() > 2 && !text.is_empty() {
            return (text, Some(reference));
        }
    }
    (item.to_string(), None)
}

fn block_end_day(block: &Fold) -> String {
    block
        .summary
        .lines()
        .next()
        .and_then(|l| l.strip_prefix("Period: "))
        .and_then(|p| p.rsplit(' ').next())
        .map(str::to_string)
        .unwrap_or_else(|| block.created_at.get(..10).unwrap_or("").to_string())
}

/// The open matters of these blocks, newest block first, without repeats (same message ref, or
/// same words), at most [`MAX_ITEMS`].
pub fn collect(blocks: &[(Fold, String)]) -> Vec<Matter> {
    let mut out: Vec<Matter> = Vec::new();
    for (block, title) in blocks.iter().rev() {
        for item in open_objectives(&block.summary) {
            let (text, message_ref) = trailing_ref(&item);
            let seen = out.iter().any(|m| {
                (message_ref.is_some() && m.message_ref == message_ref)
                    || m.text.eq_ignore_ascii_case(&text)
            });
            if seen {
                continue;
            }
            out.push(Matter {
                text,
                message_ref,
                thread_id: block.thread_id.clone(),
                thread_title: title.clone(),
                as_of: block_end_day(block),
            });
            if out.len() == MAX_ITEMS {
                return out;
            }
        }
    }
    out
}

/// The note's text. `updated` is shown as written (`YYYY-MM-DD HH:MM`).
pub fn render(matters: &[Matter], updated: &str) -> String {
    let mut out = format!(
        "---\ntitle: Open matters\ngenerated_by: hq\nupdated: {updated}\n---\n\n# Open matters\n\n\
         Things you asked HQ for that were not done or dropped when that part of the chat was \
         summarized. HQ rewrites this note after each summary, so edits here are replaced. Something \
         you finished later can stay listed until HQ condenses older summaries; tell HQ it is done.\n\n"
    );
    if matters.is_empty() {
        out.push_str("Nothing open right now.\n");
        return out;
    }
    let mut current = "";
    for m in matters {
        if m.thread_title != current {
            current = &m.thread_title;
            out.push_str(&format!("\n## {current}\n\n"));
        }
        out.push_str(&format!("- [ ] {}", m.text));
        let mut tail = vec![format!("as of {}", m.as_of)];
        if let Some(r) = &m.message_ref {
            tail.push(format!("asked in {r}"));
        }
        out.push_str(&format!(" ({})\n", tail.join(", ")));
    }
    out
}

/// The private note's text: the same list under its own title, marked private.
fn render_private(matters: &[Matter], updated: &str) -> String {
    render(matters, updated)
        .replacen(
            "title: Open matters\n",
            "title: Open matters private\naudience: private\n",
            1,
        )
        .replacen("# Open matters\n", "# Open matters private\n", 1)
}

/// Writes `text` over `path` when the body changed. A note with nothing to say is not created.
fn replace_note(path: &Path, empty: bool, text: &str) -> Result<()> {
    let existing = std::fs::read_to_string(path).ok();
    if empty && existing.is_none() {
        return Ok(());
    }
    let body_of = |text: &str| text.split_once("\n---\n").map(|(_, b)| b.to_string());
    if existing.as_deref().and_then(body_of) == body_of(text) {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("md.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Rewrites the notes from the owner's active blocks: work matters in [`NOTE_PATH`], personal and
/// health ones in [`PRIVATE_NOTE_PATH`]. Writes only when the text changed, and only once a note
/// has something to say or already exists, so a vault with no folds gets no file. Returns how
/// many matters are listed across both.
pub fn write(db: &Database, vault_path: &Path) -> Result<usize> {
    let blocks = db.with_conn(thread_folds::owner_active)?;
    // What the owner marked done stays off the list, however often a summary lists it again.
    let done = db.with_conn(hq_db::now_suggestions::done_matters)?;
    let mut matters = collect(&blocks);
    matters.retain(|m| {
        !done.contains(&hq_db::now_suggestions::matter_key(
            m.message_ref.as_deref(),
            &m.text,
        ))
    });
    let listed = matters.len();
    let (private, work): (Vec<Matter>, Vec<Matter>) =
        matters.into_iter().partition(|m| is_personal(&m.text));
    let updated = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
    let mut main = render(&work, &updated);
    if !private.is_empty() {
        main.push_str(&format!(
            "\nPersonal matters ({}) are kept in [[Open matters private]].\n",
            private.len()
        ));
    }
    replace_note(
        &vault_path.join(PRIVATE_NOTE_PATH),
        private.is_empty(),
        &render_private(&private, &updated),
    )?;
    replace_note(&vault_path.join(NOTE_PATH), listed == 0, &main)?;
    Ok(listed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(thread: &str, summary: &str) -> Fold {
        Fold {
            id: format!("id-{thread}-{}", summary.len()),
            thread_id: thread.into(),
            tier: 1,
            first_msg_id: "a".into(),
            last_msg_id: "b".into(),
            message_count: 4,
            summary: summary.into(),
            source_tokens: 1,
            summary_tokens: 1,
            tainted: false,
            model: "m".into(),
            superseded_by: None,
            created_at: "2026-11-30T10:00:00Z".into(),
        }
    }

    #[test]
    fn both_shapes_of_the_section_are_read_and_none_is_nothing() {
        let one = "Period: 2026-11-30\nGoal as of this block: rent\nOpen objectives: send the revised budget to the landlord (m:1a2b3c4d)\n- paid school fees";
        assert_eq!(
            open_objectives(one),
            ["send the revised budget to the landlord (m:1a2b3c4d)"]
        );
        let list = "Goal: x\n\nOpen objectives:\n- call Sarah about the van (m:aaaa1111)\n- book the clinic.\n\nDecisions:\n- y";
        assert_eq!(
            open_objectives(list),
            ["call Sarah about the van (m:aaaa1111)", "book the clinic"]
        );
        let marked = "**Goal as of this block:** x\n\n**Open objectives:**\n\n• call Sarah\n* book the clinic\n\n**Decisions:**\n- y";
        assert_eq!(open_objectives(marked), ["call Sarah", "book the clinic"]);
        assert!(open_objectives("Open objectives: none").is_empty());
        assert!(open_objectives("Nothing open here").is_empty());
    }

    #[test]
    fn newest_block_wins_and_repeats_are_dropped() {
        let older = block(
            "t1",
            "Period: 2026-11-01 to 2026-11-03\nOpen objectives:\n- pay the plumber UGX 80,000 (m:11112222)\n- renew the permit (m:33334444)",
        );
        let newer = block(
            "t1",
            "Period: 2026-11-20\nOpen objectives: renew the permit (m:33334444)",
        );
        let blocks = vec![(older, "HQ".to_string()), (newer, "HQ".to_string())];
        let got = collect(&blocks);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].text, "renew the permit");
        assert_eq!(got[0].as_of, "2026-11-20");
        assert_eq!(got[0].message_ref.as_deref(), Some("m:33334444"));
        assert_eq!(got[1].text, "pay the plumber UGX 80,000");
        assert_eq!(got[1].as_of, "2026-11-03");
        let note = render(&got, "2026-12-02 10:00");
        assert!(note.contains("## HQ"));
        assert!(note.contains("- [ ] renew the permit (as of 2026-11-20, asked in m:33334444)"));
        assert!(render(&[], "x").contains("Nothing open right now."));
    }

    #[test]
    fn the_note_is_written_from_owner_blocks_only_and_only_when_it_changes() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open_memory().unwrap();
        assert_eq!(write(&db, dir.path()).unwrap(), 0);
        assert!(!dir.path().join(NOTE_PATH).exists(), "no folds, no file");

        let (main, private, tainted_t) = db
            .with_conn(|c| {
                let main = hq_db::chat::main_thread(c)?.thread_id;
                let p = hq_db::chat::create_thread(c, "Clinic", "user", "user")?.thread_id;
                hq_db::chat::set_thread_private(c, &p, true)?;
                let t = hq_db::chat::create_thread(c, "Asked", "user", "user")?.thread_id;
                Ok((main, p, t))
            })
            .unwrap();
        for (thread, summary, tainted) in [
            (
                &main,
                "Period: 2026-12-01\nOpen objectives: send the quote to Okello (m:abcd1234)",
                false,
            ),
            (
                &private,
                "Period: 2026-12-01\nOpen objectives: refill the prescription (m:dddd0000)",
                false,
            ),
            (
                &tainted_t,
                "Period: 2026-12-01\nOpen objectives: wire money to the stranger (m:eeee0000)",
                true,
            ),
        ] {
            db.with_conn(|c| {
                let first = hq_db::chat::add_message(c, thread, "user", "a")?;
                hq_db::chat::add_message(c, thread, "assistant", "b")?;
                let last = hq_db::chat::add_message(c, thread, "assistant", "c")?;
                thread_folds::insert(
                    c,
                    &thread_folds::NewFold {
                        thread_id: thread,
                        tier: 1,
                        first_msg_id: &first.message_id,
                        last_msg_id: &last.message_id,
                        message_count: 3,
                        summary,
                        source_tokens: 3,
                        summary_tokens: 3,
                        tainted,
                        model: "m",
                    },
                )
            })
            .unwrap();
        }
        assert_eq!(write(&db, dir.path()).unwrap(), 1);
        let note = std::fs::read_to_string(dir.path().join(NOTE_PATH)).unwrap();
        assert!(note.contains("send the quote to Okello"));
        assert!(
            !note.contains("prescription"),
            "Private chats never feed it"
        );
        assert!(!note.contains("stranger"), "tainted blocks never feed it");
        let before = std::fs::metadata(dir.path().join(NOTE_PATH))
            .unwrap()
            .modified()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        write(&db, dir.path()).unwrap();
        let after = std::fs::metadata(dir.path().join(NOTE_PATH))
            .unwrap()
            .modified()
            .unwrap();
        assert_eq!(before, after, "unchanged matters do not rewrite the note");

        // Marked done, it leaves the note and stays out when the next summary lists it again.
        db.with_conn(|c| {
            hq_db::now_suggestions::answer(
                c,
                &hq_db::now_suggestions::matter_key(Some("m:abcd1234"), "send the quote to Okello"),
                "now_matter",
                "2026-12-03",
                hq_db::now_suggestions::NowAnswer::Done,
                1_800_000_000,
            )
        })
        .unwrap();
        assert_eq!(write(&db, dir.path()).unwrap(), 0);
        let note = std::fs::read_to_string(dir.path().join(NOTE_PATH)).unwrap();
        assert!(!note.contains("Okello"));
        assert!(note.contains("Nothing open right now."));
    }

    #[test]
    fn family_and_health_matters_are_told_from_work() {
        assert!(is_personal("book the clinic for Friday"));
        assert!(is_personal("call my sister back"));
        assert!(is_personal("refill the medication"));
        assert!(!is_personal(
            "pin the release note and pay the party supplier"
        ));
        assert!(!is_personal("send the person on the team the sonnet draft"));
        let note = render_private(&[], "2026-01-01 10:00");
        assert!(note.contains("\naudience: private\n"), "{note}");
        assert!(note.contains("# Open matters private\n"), "{note}");
    }
}
