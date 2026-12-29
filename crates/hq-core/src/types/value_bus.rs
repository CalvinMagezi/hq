use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValueKind {
    ActionNeeded,
    Proposal,
    Fyi,
}

impl ValueKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            ValueKind::ActionNeeded => "action_needed",
            ValueKind::Proposal => "proposal",
            ValueKind::Fyi => "fyi",
        }
    }
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "action_needed" => Some(ValueKind::ActionNeeded),
            "proposal" => Some(ValueKind::Proposal),
            "fyi" => Some(ValueKind::Fyi),
            _ => None,
        }
    }
    /// Base ranking score by kind. The ranker may refine this later (SP2).
    pub fn base_score(&self) -> f64 {
        match self {
            ValueKind::ActionNeeded => 0.9,
            ValueKind::Proposal => 0.8,
            ValueKind::Fyi => 0.3,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValueState {
    Pending,
    Routed,
    Delivered,
    Engaged,
    Dismissed,
    Expired,
}

impl ValueState {
    pub fn as_str(&self) -> &'static str {
        match self {
            ValueState::Pending => "pending",
            ValueState::Routed => "routed",
            ValueState::Delivered => "delivered",
            ValueState::Engaged => "engaged",
            ValueState::Dismissed => "dismissed",
            ValueState::Expired => "expired",
        }
    }
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "pending" => Some(ValueState::Pending),
            "routed" => Some(ValueState::Routed),
            "delivered" => Some(ValueState::Delivered),
            "engaged" => Some(ValueState::Engaged),
            "dismissed" => Some(ValueState::Dismissed),
            "expired" => Some(ValueState::Expired),
            _ => None,
        }
    }
}

/// A normalized unit of value the system wants to surface. The durable artifact
/// (vault note) is referenced by `artifact_path`; this item is the signal.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValueItem {
    pub id: String,
    pub source_task: String,
    pub kind: ValueKind,
    pub title: String,
    pub body: String,
    /// A file in the vault this item hands over (an export under `Exports/`), as a vault-relative
    /// path. Set only by runtime code that checked it (`ValueItem::with_file`); the clients open
    /// it through the app with the owner's own sign-in, and a push never carries its name.
    pub artifact_path: Option<String>,
    pub score: f64,
    pub dedup_key: Option<String>,
    pub state: ValueState,
    pub created_at: DateTime<Utc>,
    pub routed_at: Option<DateTime<Utc>>,
    pub delivered_at: Option<DateTime<Utc>>,
    pub engaged_at: Option<DateTime<Utc>>,
    pub expires_at: Option<DateTime<Utc>>,
    pub engagement: Option<String>,
    /// A page of the web app this item opens, a same-origin path such as `/tasks`.
    #[serde(default)]
    pub link: Option<String>,
    /// Only the owner can decide it (sign-in, connector, owner approval, escalation, data loss).
    /// Set by the runtime that raises the item, never from a tool argument.
    #[serde(default)]
    pub owner_only: bool,
}

const DEFAULT_TTL_DAYS: i64 = 7;

/// Source of a due-date reminder for a task the person made in chat. Pushed like `notify_owner`.
pub const DUE_REMINDER_SOURCE: &str = "due_reminder";

/// Source of a reminder the owner set (`hq_db::reminders`). Pushed, and never silenceable: the
/// owner asked for it at that time.
pub const REMINDER_SOURCE: &str = "reminder";

/// Source of the line a CI watch (`pr_watch`) leaves when the pull requests it follows settle: green,
/// failed or timed out. The owner asked for it, so it is pushed like a reminder; it names the
/// repository and pull request numbers, never a title or anything a check printed.
pub const PR_WATCH_SOURCE: &str = "pr_watch";

/// Source of the word a watcher (`watcher`) sends when what it waits for happens, or does not by
/// its deadline. The owner asked for it, so it is pushed like a reminder; it carries the watch's
/// own words, never text from a page or a message.
pub const WATCHER_SOURCE: &str = "watcher";

/// Source of the word that a meeting the owner pressed "Take notes" on is filed, or had nothing to
/// file. The owner asked for the notes, so it is pushed like a reminder; it names a date, never a
/// title, a person or anything that was said.
pub const MEET_NOTES_SOURCE: &str = "meet_notes";

/// Source of the weekly adoption digest: how the person uses HQ.
pub const ADOPTION_DIGEST_SOURCE: &str = "adoption_digest";

/// Inbox items that describe how the person uses HQ. They are shown only in the owner's own apps
/// (the web inbox, the phone app reading its HQ) and never leave through a third party: no web
/// push (which crosses Google's, Apple's or Mozilla's push service), no model prompt, no chat
/// relay. See `docs/security/ADOPTION_DATA.md`.
/// Source name of the weekly item that brings up something the owner saved.
pub const COLLECTION_TIP_SOURCE: &str = "collection_tip";
/// Source name of the item that says a step the owner scheduled is back in their chat.
pub const SCHEDULED_OFFER_SOURCE: &str = "scheduled_offer";
/// Source of the one rolling item per day that counts finished and stopped helpers.
pub const FLEET_DIGEST_SOURCE: &str = "fleet-digest";
/// Source of the item that says a coding-agent lane's allowance is running low. How much of a
/// vendor allowance the owner has used stays on their own devices too.
pub const LANE_QUOTA_SOURCE: &str = "lane-quota";

/// Source of the daily brief: the next step of each focus lane. Shown on the owner's devices only.
pub const DAILY_BRIEF_SOURCE: &str = "daily_brief";
/// Source of the weekly item that says there is no backup, or that the newest is stale. Shown on
/// the owner's devices only: it says nothing about the content, but there is no reason to send a
/// word about the state of their backups through a push service.
pub const BACKUP_DIGEST_SOURCE: &str = "backup_digest";
/// Source of the weekly finance reminder: how many ledger rows wait and how old the newest
/// transaction is. Numbers only, and what a person spends is never sent through a push service.
pub const FINANCE_NUDGE_SOURCE: &str = "finance_nudge";
/// The notes check's weekly note and its offer to fix links. They name notes and the words
/// linked in them, so they are shown on the owner's own devices only.
pub const VAULT_HEALTH_SOURCE: &str = "vault_health";
/// Source of the weekly item that says what changed in HQ's identity note. Shown on the owner's
/// devices only.
pub const IDENTITY_DIGEST_SOURCE: &str = "identity_digest";
/// Source of the item a scheduled dashboard snapshot leaves: the note's name and where the files
/// are. Shown on the owner's devices only.
pub const SUITE_REFRESH_SOURCE: &str = "suite-dashboard-refresh";
/// Source of the item that says HQ noticed a standing rule in what the owner typed and waits for
/// their Keep. It carries the owner's own sentence, so it is shown on their devices only.
pub const RULE_SUGGESTION_SOURCE: &str = "rule_suggestion";
/// Source of the item that says an agent in one of the owner's own terminals has waited on them
/// for a while. It names the agent kind, the space and the computer, never what the agent printed,
/// and it is shown on the owner's devices only. It counts against the nudge budget.
pub const DESK_WAIT_SOURCE: &str = "desk_agent_waiting";
/// Source of the item that says one of the owner's computers runs a host older than HQ, or refused
/// a call for being too old. It names the computer and the two builds, and it is shown on the
/// owner's devices only. It counts against the nudge budget.
pub const HOST_BEHIND_SOURCE: &str = "host_behind";
/// Source of the item that says one of the owner's computers has not answered for a day, so HQ
/// cannot keep it current. It names the computer only, is shown on the owner's devices only, and
/// counts against the nudge budget.
pub const HOST_SILENT_SOURCE: &str = "host_silent";
/// Source of the item that says one of the owner's computers is under the free disk space it keeps,
/// how much HQ could give back there and what that costs to get back. It names the computer and
/// plain ids, never a path, and it is shown on the owner's devices only. It counts against the nudge
/// budget. It offers `host_clean`, which asks once before anything is removed.
pub const HOST_DISK_SOURCE: &str = "host_disk";
/// Source of what HQ noticed about itself: a bug or a slowdown since an update, or a disk that is
/// filling up. It names places in HQ and computers, and it is shown on the owner's devices only. It
/// counts against the nudge budget.
pub const SELF_WATCH_SOURCE: &str = "self_watch";
/// Source of the one item that says how a night of testing went (`hq_tools::night_tests`). It names
/// the owner's projects and computers, and it is shown on the owner's devices only.
pub const NIGHT_TESTS_SOURCE: &str = "night_tests";
/// Source of the item that says a test of an app is over (`hq_tools::app_test`). It names the
/// owner's project, so it is shown on their devices only.
pub const APP_TEST_SOURCE: &str = "app_test";
/// Source of the morning, midday and evening briefs. Task titles are in the stored brief, so they
/// are shown on the owner's devices only. They keep their own daily cap and back-off
/// (`hq_core::briefs`), so they are not in the shared nudge budget: a quiet day's brief can never
/// take the slot a broken backup needs, and a tip can never take a brief's.
pub use crate::briefs::BRIEF_SOURCE;
pub const DEVICE_ONLY_SOURCES: &[&str] = &[
    BRIEF_SOURCE,
    crate::pulse::RETURN_SOURCE,
    crate::handoff::SOURCE,
    HOST_BEHIND_SOURCE,
    HOST_SILENT_SOURCE,
    HOST_DISK_SOURCE,
    SELF_WATCH_SOURCE,
    NIGHT_TESTS_SOURCE,
    APP_TEST_SOURCE,
    DESK_WAIT_SOURCE,
    SUITE_REFRESH_SOURCE,
    VAULT_HEALTH_SOURCE,
    FINANCE_NUDGE_SOURCE,
    DAILY_BRIEF_SOURCE,
    LANE_QUOTA_SOURCE,
    FLEET_DIGEST_SOURCE,
    ADOPTION_DIGEST_SOURCE,
    BACKUP_DIGEST_SOURCE,
    COLLECTION_TIP_SOURCE,
    SCHEDULED_OFFER_SOURCE,
    IDENTITY_DIGEST_SOURCE,
    RULE_SUGGESTION_SOURCE,
];

/// Source of the weekly digest of tools that keep failing.
pub const TOOL_FAILURE_DIGEST_SOURCE: &str = "tool_failure_digest";
/// Source of the daily task stale pass report (HQ's own bookkeeping).
pub const STALE_PASS_SOURCE: &str = "task_stale_pass";
/// Source of the weekly task audit digest.
pub const TASK_AUDIT_SOURCE: &str = "task_audit_digest";

/// Digests that are not in [`DEVICE_ONLY_SOURCES`] but are the same kind of thing: HQ telling the
/// owner about itself on a schedule.
pub const DIGEST_SOURCES: &[&str] = &[
    TOOL_FAILURE_DIGEST_SOURCE,
    STALE_PASS_SOURCE,
    TASK_AUDIT_SOURCE,
];

/// Sources that tell the owner about a habit, a score or a feature rather than about something
/// that is broken or waiting: they share [`TIP_DAILY_CAP`] of the nudge budget, so a weekly
/// digest can never take the slot a failing disk, a lagging computer or a lane's allowance needs.
pub const TIP_SOURCES: &[&str] = &[
    ADOPTION_DIGEST_SOURCE,
    COLLECTION_TIP_SOURCE,
    IDENTITY_DIGEST_SOURCE,
    VAULT_HEALTH_SOURCE,
    FINANCE_NUDGE_SOURCE,
    TOOL_FAILURE_DIGEST_SOURCE,
    TASK_AUDIT_SOURCE,
];

/// Most [`TIP_SOURCES`] items raised in a rolling 24 hours.
pub const TIP_DAILY_CAP: usize = 1;

/// The sources that stop for a while once the owner has left their last few items unread
/// (`hq_db::nudge_backoff`): the tips, and the daily brief. What is broken or asked of the owner
/// (a backup gap, a lagging computer, a lane's allowance, a request) is never in this list.
pub const BACK_OFF_SOURCES: &[&str] = &[
    DAILY_BRIEF_SOURCE,
    ADOPTION_DIGEST_SOURCE,
    COLLECTION_TIP_SOURCE,
    IDENTITY_DIGEST_SOURCE,
    VAULT_HEALTH_SOURCE,
    FINANCE_NUDGE_SOURCE,
    TOOL_FAILURE_DIGEST_SOURCE,
    TASK_AUDIT_SOURCE,
];

/// Most housekeeping items (every [`DEVICE_ONLY_SOURCES`] and [`DIGEST_SOURCES`] source together)
/// that may be raised in a rolling 24 hours. `hq_db::value_items::emit` enforces it, so no
/// producer has to know about the others. Items the owner has to answer are exempt.
pub const NUDGE_DAILY_CAP: usize = 3;

impl ValueItem {
    pub fn new(
        source_task: impl Into<String>,
        kind: ValueKind,
        title: impl Into<String>,
        body: impl Into<String>,
    ) -> Self {
        let now = Utc::now();
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            source_task: source_task.into(),
            kind,
            title: title.into(),
            body: body.into(),
            artifact_path: None,
            score: kind.base_score(),
            dedup_key: None,
            state: ValueState::Pending,
            created_at: now,
            routed_at: None,
            delivered_at: None,
            engaged_at: None,
            expires_at: Some(now + Duration::days(DEFAULT_TTL_DAYS)),
            engagement: None,
            link: None,
            // An owner's own agent proposing something is the owner's to answer.
            owner_only: kind == ValueKind::Proposal,
        }
    }

    pub fn with_dedup_key(mut self, key: impl Into<String>) -> Self {
        self.dedup_key = Some(key.into());
        self
    }

    /// Marks the item as one only the owner can decide. For runtime code, not tool input.
    pub fn owner_only(mut self, owner_only: bool) -> Self {
        self.owner_only = owner_only;
        self
    }

    /// Attaches a vault file the owner can open from this item. The caller has checked the path.
    pub fn with_file(mut self, rel_path: impl Into<String>) -> Self {
        self.artifact_path = Some(rel_path.into());
        self
    }

    pub fn with_link(mut self, link: impl Into<String>) -> Self {
        self.link = Some(link.into());
        self
    }

    /// Whether this item is housekeeping that counts against [`NUDGE_DAILY_CAP`]: a nudge or digest
    /// from one of HQ's scheduled producers. Anything the owner has to decide (an approval, a
    /// proposal, an action-needed item, an owner-only item) is exempt, and so is a reminder the
    /// owner set (its source is in neither list).
    pub fn counts_against_nudge_budget(&self) -> bool {
        !self.owner_only
            && !matches!(self.kind, ValueKind::Proposal | ValueKind::ActionNeeded)
            && is_budgeted_source(&self.source_task)
    }

    /// Whether this item may only be shown on the owner's own devices ([`DEVICE_ONLY_SOURCES`]).
    pub fn is_device_only(&self) -> bool {
        DEVICE_ONLY_SOURCES.contains(&self.source_task.as_str())
    }
}

/// Whether `source` is one of the housekeeping sources the nudge budget covers.
pub fn is_budgeted_source(source: &str) -> bool {
    source != BRIEF_SOURCE
        && source != crate::pulse::RETURN_SOURCE
        && (DEVICE_ONLY_SOURCES.contains(&source) || DIGEST_SOURCES.contains(&source))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_housekeeping_the_owner_need_not_answer_counts_against_the_budget() {
        let nudge = ValueItem::new(BACKUP_DIGEST_SOURCE, ValueKind::Fyi, "t", "b");
        assert!(nudge.counts_against_nudge_budget());
        assert!(
            ValueItem::new(STALE_PASS_SOURCE, ValueKind::Fyi, "t", "b")
                .counts_against_nudge_budget()
        );
        // An approval, an owner-only item and a reminder the owner set are never held back.
        let ask = ValueItem::new(VAULT_HEALTH_SOURCE, ValueKind::Proposal, "t", "b");
        assert!(!ask.counts_against_nudge_budget());
        assert!(!nudge.clone().owner_only(true).counts_against_nudge_budget());
        assert!(
            !ValueItem::new(REMINDER_SOURCE, ValueKind::Fyi, "t", "b")
                .counts_against_nudge_budget()
        );
        assert!(
            !ValueItem::new("agent_notify", ValueKind::Fyi, "t", "b").counts_against_nudge_budget()
        );
    }

    #[test]
    fn tips_and_back_off_sources_are_all_budgeted_and_never_urgent() {
        for s in TIP_SOURCES.iter().chain(BACK_OFF_SOURCES) {
            assert!(is_budgeted_source(s), "{s} is not under the nudge budget");
        }
        for urgent in [
            BACKUP_DIGEST_SOURCE,
            HOST_BEHIND_SOURCE,
            HOST_SILENT_SOURCE,
            HOST_DISK_SOURCE,
            SELF_WATCH_SOURCE,
            LANE_QUOTA_SOURCE,
            DESK_WAIT_SOURCE,
            RULE_SUGGESTION_SOURCE,
        ] {
            assert!(!TIP_SOURCES.contains(&urgent));
            assert!(!BACK_OFF_SOURCES.contains(&urgent));
        }
    }

    #[test]
    fn kind_roundtrips_through_str() {
        for k in [ValueKind::ActionNeeded, ValueKind::Proposal, ValueKind::Fyi] {
            assert_eq!(ValueKind::from_str(k.as_str()), Some(k));
        }
        assert_eq!(ValueKind::from_str("nope"), None);
    }

    #[test]
    fn state_roundtrips_through_str() {
        for s in [
            ValueState::Pending,
            ValueState::Routed,
            ValueState::Delivered,
            ValueState::Engaged,
            ValueState::Dismissed,
            ValueState::Expired,
        ] {
            assert_eq!(ValueState::from_str(s.as_str()), Some(s));
        }
    }

    #[test]
    fn new_item_defaults_are_sane() {
        let item = ValueItem::new(
            "email-triage",
            ValueKind::ActionNeeded,
            "Reply needed",
            "body",
        );
        assert_eq!(item.state, ValueState::Pending);
        assert_eq!(item.kind, ValueKind::ActionNeeded);
        assert_eq!(item.source_task, "email-triage");
        assert!((item.score - 0.9).abs() < f64::EPSILON);
        assert!(item.expires_at.is_some());
        assert!(item.artifact_path.is_none());
        assert!(!item.id.is_empty());
    }

    #[test]
    fn builders_set_optional_fields() {
        let item =
            ValueItem::new("memory-consolidation", ValueKind::Fyi, "t", "b").with_dedup_key("k1");
        assert_eq!(item.dedup_key.as_deref(), Some("k1"));
    }
}
