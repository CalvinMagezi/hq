//! Two rules a context packet applies to each source: how long its facts stay current, and
//! whether it may go into writing meant for someone outside.

use chrono::{DateTime, NaiveDate, Utc};
use hq_core::types::Note;

/// What a note declares itself to be, from `type` or the older `noteType` property.
fn note_kind(note: &Note) -> String {
    ["type", "noteType"]
        .iter()
        .find_map(|k| note.frontmatter.get(*k).and_then(|v| v.as_str()))
        .map(|s| s.trim().to_lowercase())
        .unwrap_or_default()
}

/// Kinds that record one day and never describe the present.
const RECORD_KINDS: &[&str] = &["research", "log", "export"];
/// Days a live fact (a version, a host, a count, a price) is trusted.
const FACT_DAYS: i64 = 30;
/// Days a plan or brief is trusted.
const PLAN_DAYS: i64 = 60;
/// Days a description of a person or an organisation is trusted.
const IDENTITY_DAYS: i64 = 180;

/// The review policy a note's kind sets, if it sets one.
pub(crate) fn kind_policy_days(note: &Note) -> Option<i64> {
    // Notes HQ made from its memories describe whatever was true that week.
    if note.path.starts_with("Notebooks/Memories/") {
        return Some(FACT_DAYS);
    }
    match note_kind(note).as_str() {
        "fact-sheet" | "facts" => Some(FACT_DAYS),
        "brief" | "handover" | "plan" => Some(PLAN_DAYS),
        "person" | "organisation" | "organization" => Some(IDENTITY_DAYS),
        _ => None,
    }
}

/// The kind of a note that is history by nature, when it is one.
pub(crate) fn record_kind(note: &Note) -> Option<String> {
    let kind = note_kind(note);
    RECORD_KINDS.contains(&kind.as_str()).then_some(kind)
}

/// When the note's facts were last written: its `updated` property when it has a readable one,
/// else the file's modified time. A move or a reformat changes the second and not the first.
pub(crate) fn written_on(note: &Note) -> (DateTime<Utc>, &'static str) {
    note.frontmatter
        .get("updated")
        .and_then(|v| v.as_str())
        .and_then(parse_day)
        .map_or((note.modified_at, "last edited"), |d| (d, "marked updated"))
}

/// An RFC 3339 time or a plain `YYYY-MM-DD` day (read as its end).
pub(crate) fn parse_day(raw: &str) -> Option<DateTime<Utc>> {
    if let Ok(dt) = DateTime::parse_from_rfc3339(raw) {
        return Some(dt.with_timezone(&Utc));
    }
    let day = NaiveDate::parse_from_str(raw, "%Y-%m-%d").ok()?;
    Some(day.and_hms_opt(23, 59, 59)?.and_utc())
}

/// Writing that is for an outsider by its own name.
const OUTWARD_PHRASES: &[&str] = &[
    "press release",
    "pitch deck",
    "investor pitch",
    "grant application",
    "cover letter",
    "for someone outside",
];

/// People outside the owner's own circle that a draft might be addressed to.
const OUTSIDERS: &[&str] = &[
    "investor",
    "investors",
    "donor",
    "donors",
    "funder",
    "funders",
    "sponsor",
    "sponsors",
    "client",
    "clients",
    "customer",
    "customers",
    "partner",
    "partners",
    "supplier",
    "suppliers",
    "bank",
    "press",
    "media",
    "journalist",
    "public",
    "website",
    "ministry",
    "government",
];

/// Words that say something is being written.
const WRITING: &[&str] = &[
    "draft",
    "write",
    "compose",
    "prepare",
    "email",
    "send",
    "reply",
    "letter",
    "proposal",
    "pitch",
    "deck",
    "summary",
    "summarise",
    "summarize",
    "brief",
    "apply",
    "application",
    "publish",
    "post",
    "flyer",
    "brochure",
    "message",
];

/// Whether the work reads like writing meant for someone outside. A wrong yes only leaves private
/// notes out, with a gap that says so; a wrong no could put them in a stranger's inbox, so the
/// lists lean towards yes.
pub(crate) fn reads_outward(text: &str) -> bool {
    let lower = text.to_lowercase();
    if OUTWARD_PHRASES.iter().any(|p| lower.contains(p)) {
        return true;
    }
    let words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric()).collect();
    words.iter().any(|w| OUTSIDERS.contains(w)) && words.iter().any(|w| WRITING.contains(w))
}

/// Whether a note is kept out of outward drafts: it says so in `audience`, or it sits in the
/// owner's people, money or family folders.
pub(crate) fn is_private(path: &str, note: &Note) -> bool {
    let audience = note
        .frontmatter
        .get("audience")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_lowercase());
    matches!(audience.as_deref(), Some("private" | "family"))
        || matches!(hq_vault::rel_path::owner_only_folder(path), Ok(Some(_)))
}

/// Whether the work asks for this note by its path, its file name or a link to it. A bare name
/// in a sentence does not count: `Jane Doe Foundation` is not a request for the `jane-doe` note.
pub(crate) fn named_in(text: &str, path: &str) -> bool {
    let text = text.to_lowercase();
    let path = path.to_lowercase();
    let file = path.rsplit('/').next().unwrap_or(&path);
    let stem = file.strip_suffix(".md").unwrap_or(file);
    text.contains(&path) || text.contains(file) || text.contains(&format!("[[{stem}]]"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_draft_for_an_outsider_reads_outward() {
        for text in [
            "draft a one-paragraph summary of the farm for an investor",
            "Write an email to the client about the delay",
            "prepare the pitch deck",
            "cover letter for the job",
        ] {
            assert!(reads_outward(text), "{text}");
        }
    }

    #[test]
    fn ordinary_work_does_not_read_outward() {
        for text in [
            "review last week's tasks",
            "what did the investor say?",
            "write the migration for the new table",
        ] {
            assert!(!reads_outward(text), "{text}");
        }
    }

    #[test]
    fn a_note_is_named_by_path_file_or_link_and_not_by_a_loose_name() {
        let path = "Notebooks/People/jane-doe.md";
        assert!(named_in("use Notebooks/People/jane-doe.md", path));
        assert!(named_in("see jane-doe.md", path));
        assert!(named_in("from [[Jane-Doe]]", path));
        assert!(!named_in("the Jane Doe Foundation", path));
    }
}
