//! Work intake: the pure rules for bringing meetings, mail and calendar events into HQ. No I/O
//! and no model here; `hq-db` keeps the rows and `hq-tools` does the landing.
//!
//! An adapter reads one source and turns each thing into an [`Item`] with a [`Plan`]. The plan is
//! made by rules on this device. Everything in an item came from outside HQ, so it can at most
//! become a note or a task the owner has not yet accepted, never an action.

pub mod finance;
pub mod notes;

use chrono::NaiveDate;
use sha2::{Digest, Sha256};

/// Where an item came from. The names are the ones `intake_items.source` accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Gmail,
    Calendar,
    Drive,
    GeminiNotes,
    Otter,
    Todoist,
    /// Captions of a Meet call the owner pressed "Take notes" on.
    MeetCaptions,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Gmail => "gmail",
            Source::Calendar => "calendar",
            Source::Drive => "drive",
            Source::GeminiNotes => "gemini_notes",
            Source::Otter => "otter",
            Source::Todoist => "todoist",
            Source::MeetCaptions => "meet_captions",
        }
    }
}

/// Who may see what an item holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Privacy {
    Open,
    /// Client and project folders: ask before it leaves.
    Ask,
    /// Never sent to a cloud model and never leaves the device.
    LocalOnly,
}

/// Folders under `Notebooks/` whose contents stay on the device.
const LOCAL_ONLY_FOLDERS: [&str; 3] = ["Finances", "Family", "People"];
const ASK_FOLDERS: [&str; 1] = ["Projects"];

impl Privacy {
    pub fn as_str(self) -> &'static str {
        match self {
            Privacy::Open => "open",
            Privacy::Ask => "ask",
            Privacy::LocalOnly => "local_only",
        }
    }

    /// The class of a vault folder, such as `Notebooks/Finances`.
    pub fn for_folder(folder: &str) -> Privacy {
        let mut parts = folder.split('/').filter(|p| !p.is_empty());
        let top = parts.next().unwrap_or("");
        let second = if top.eq_ignore_ascii_case("Notebooks") {
            parts.next().unwrap_or("")
        } else {
            top
        };
        let is = |list: &[&str]| list.iter().any(|f| f.eq_ignore_ascii_case(second));
        if is(&LOCAL_ONLY_FOLDERS) {
            Privacy::LocalOnly
        } else if is(&ASK_FOLDERS) {
            Privacy::Ask
        } else {
            Privacy::Open
        }
    }
}

/// A title as two sources would agree on it: lower case, letters and digits, single spaces, and
/// without the words a source adds ("Notes by Gemini", "Notes:").
pub fn normalise_title(title: &str) -> String {
    let lower = title.to_lowercase();
    let lower = lower.trim();
    let lower = lower.strip_prefix("notes:").unwrap_or(lower);
    let lower = lower.replace("notes by gemini", " ");
    lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Where meeting notes live, one file per meeting: `YYYY-MM-DD - <title>.md`.
pub const MEETINGS_FOLDER: &str = "Notebooks/Meetings";

/// The same meeting seen in two places has the same fingerprint. Participants are left out
/// because a notification mail does not list them.
pub fn fingerprint(title: &str, date: NaiveDate) -> String {
    let mut hash = Sha256::new();
    hash.update(format!("{}|{date}", normalise_title(title)));
    hex::encode(&hash.finalize()[..16])
}

/// One thing a source handed over.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub source: Source,
    /// The account name from the config, such as `work`.
    pub account: String,
    pub external_id: String,
    pub fingerprint: Option<String>,
    /// About money: lands only in a local-only folder.
    pub finance: bool,
    pub plan: Plan,
}

/// What to do with an item.
#[derive(Debug, Clone, PartialEq)]
pub enum Plan {
    /// Counted and dropped; the reason is kept.
    Skip(String),
    Land(Landing),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Landing {
    pub note: Option<NoteDraft>,
    pub proposals: Vec<Proposal>,
}

/// A note to write, or to match against one the vault already holds.
#[derive(Debug, Clone, PartialEq)]
pub struct NoteDraft {
    /// Such as `Notebooks/Meetings`.
    pub folder: String,
    pub date: NaiveDate,
    pub title: String,
    /// The source's own id (a document id). A note that already names it is the same note.
    pub source_ref: String,
    pub frontmatter: Vec<(String, serde_json::Value)>,
    pub body: String,
}

/// A task the owner has not accepted yet.
#[derive(Debug, Clone, PartialEq)]
pub struct Proposal {
    pub title: String,
    pub description: String,
    /// Only a date the source text gives.
    pub due: Option<NaiveDate>,
    pub start: Option<NaiveDate>,
    /// Text to match an initiative name against (the meeting's title).
    pub initiative_hint: Option<String>,
    /// Stable for the same action of the same source.
    pub external_id: String,
    /// A `task_links` kind and ref for where it came from, besides its note.
    pub link: Option<(String, String)>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_have_the_owner_s_classes() {
        assert_eq!(
            Privacy::for_folder("Notebooks/Finances"),
            Privacy::LocalOnly
        );
        assert_eq!(
            Privacy::for_folder("Notebooks/People/x"),
            Privacy::LocalOnly
        );
        assert_eq!(Privacy::for_folder("Notebooks/Projects/a"), Privacy::Ask);
        assert_eq!(Privacy::for_folder("Notebooks/Meetings"), Privacy::Open);
    }

    #[test]
    fn a_mail_and_a_document_of_one_meeting_share_a_fingerprint() {
        let day = NaiveDate::from_ymd_opt(2026, 1, 9).unwrap();
        assert_eq!(
            fingerprint("Notes: Weekly sync", day),
            fingerprint("weekly  Sync - Notes by Gemini", day)
        );
        assert_ne!(
            fingerprint("Weekly sync", day),
            fingerprint("Weekly sync", day.succ_opt().unwrap())
        );
    }
}
