//! The places a tiny head runs beside an existing answer. A site is data: what the reference
//! answer is, the agreement it must reach before a head could take the call over, and (for a site
//! where a wrong answer loses something) the label held to a stricter bar.

use hq_db::tiny_shadow::Kind;

pub struct Site {
    pub name: &'static str,
    pub kind: Kind,
    /// Share of answers that must match the reference before the site is worth a live head.
    pub bar: f64,
    /// A label whose answers must be right this often: a head that says "skip" and is wrong
    /// loses a memory or an email.
    pub guarded: Option<(&'static str, f64)>,
    /// Text sites: word overlap with the reference at which two texts count as the same answer.
    pub min_overlap: f64,
    /// Words for the report: what the head is compared with.
    pub reference: &'static str,
}

const TRIAGE_BAR: f64 = 0.95;
const SKIP_BAR: f64 = 0.99;

/// Does a chat turn hold something worth remembering? Reference: the extraction model's own
/// importance (0.5 and up is `keep`).
pub const MEMORY_TURN: Site = Site {
    name: "memory_turn",
    kind: Kind::Label,
    bar: TRIAGE_BAR,
    guarded: Some(("skip", SKIP_BAR)),
    min_overlap: 0.0,
    reference: "the extraction model's importance, 0.5 and up is keep",
};

/// Which existing list a promoted note belongs in. Reference: where the task was placed (the
/// Jev pick when that gate is on, otherwise the name heuristic).
pub const TASK_PLACEMENT: Site = Site {
    name: "task_placement",
    kind: Kind::Label,
    bar: TRIAGE_BAR,
    guarded: None,
    min_overlap: 0.0,
    reference: "the list the note was filed under, or new_list",
};

/// Does an email need a reply? Reference: the model's CLASSIFICATION line.
pub const EMAIL_TRIAGE: Site = Site {
    name: "email_triage",
    kind: Kind::Label,
    bar: TRIAGE_BAR,
    guarded: Some(("fyi", SKIP_BAR)),
    min_overlap: 0.0,
    reference: "the model's CLASSIFICATION (needs-reply or fyi)",
};

/// Which topic a loose chat message belongs to. Reference: the topic the classifier filed it in.
pub const TOPIC_CLASSIFY: Site = Site {
    name: "topic_classify",
    kind: Kind::Label,
    bar: 0.9,
    guarded: None,
    min_overlap: 0.0,
    reference: "the topic the classifier filed the message under",
};

/// The two or three lines said about an incoming event. Reference: the model's summary, against
/// the event's own first lines.
pub const EVENT_TRIAGE: Site = Site {
    name: "event_triage",
    kind: Kind::Text,
    bar: 0.5,
    guarded: None,
    min_overlap: 0.3,
    reference: "the model's summary, against the event's first lines",
};

/// A chat's name. Reference: the model's title, against the question's first words.
pub const CHAT_TITLE: Site = Site {
    name: "chat_title",
    kind: Kind::Text,
    bar: 0.6,
    guarded: None,
    min_overlap: 0.4,
    reference: "the model's title, against the question's first words",
};

/// Does something HQ wrote on its own need the owner? There is no model call to compare with, so
/// the reference is what the owner did next (`needs_owner`). That is a proxy, not a judgment.
pub const NEEDS_OWNER: Site = Site {
    name: "needs_owner",
    kind: Kind::Label,
    bar: TRIAGE_BAR,
    guarded: Some(("fyi", SKIP_BAR)),
    min_overlap: 0.0,
    reference: "whether your next message came within an hour, before HQ wrote anything else",
};

/// The summary of a helper session that exited. Reference: the model's summary, against the last
/// lines of the output.
pub const SESSION_SUMMARY: Site = Site {
    name: "session_summary",
    kind: Kind::Text,
    bar: 0.5,
    guarded: None,
    min_overlap: 0.3,
    reference: "the model's summary, against the output's last lines",
};

/// What a saved link's page is about. Reference: the model's summary, against the page's first
/// words.
pub const LINK_SUMMARY: Site = Site {
    name: "link_summary",
    kind: Kind::Text,
    bar: 0.5,
    guarded: None,
    min_overlap: 0.3,
    reference: "the model's summary, against the page's first words",
};

pub const ALL: [&Site; 9] = [
    &MEMORY_TURN,
    &TASK_PLACEMENT,
    &EMAIL_TRIAGE,
    &TOPIC_CLASSIFY,
    &EVENT_TRIAGE,
    &CHAT_TITLE,
    &NEEDS_OWNER,
    &SESSION_SUMMARY,
    &LINK_SUMMARY,
];

pub fn find(name: &str) -> Option<&'static Site> {
    ALL.iter().copied().find(|s| s.name == name)
}
