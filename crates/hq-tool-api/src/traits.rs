//! What each tool is, declared once.
//!
//! Policy used to live in 37 hand-kept lists of tool names spread over 12 files (which keys reach a
//! tool, whether its result taints a session, whether the owner must approve it, whether a phone
//! ships its schema every turn). Whether a tool was untrusted-source or outward was decided far
//! from the tool, and a new tool had to be remembered in each list. Now every tool has one row in
//! [`table`]: the [`Trait`]s it carries. The old lists are derived from the rows ([`names`]) or
//! asked of them ([`has`]), and a test in `hq-tool-catalogue` fails for a tool with no row.
//!
//! A trait is a plain yes about one tool. Add a trait when policy code needs a new kind of
//! question, not a new list of names.

mod table;

use std::collections::HashMap;
use std::sync::OnceLock;

/// One thing a tool can be. The variants keep the meaning of the list each one replaced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum Trait {
    // Which scoped MCP keys reach the tool. An exact opt-in: a tool with none of these is denied to
    // every scoped key until its row says otherwise.
    /// A read-only key (`AGENTHQ_SPARK_API_KEY`, a read connector grant): read and status only.
    KeyRead,
    /// The presence key: the polled screen read and nothing else.
    KeyPresence,
    /// The handoff key: reads, filing and updating tasks, and starting coding-agent sessions.
    /// Code-execution equivalent on every configured host.
    KeyHandoff,
    /// The tasks key: task work and nothing on the vault or a session.
    KeyTasks,
    /// The notes key: the reads, note writes and task work.
    KeyNotes,
    /// The agent profile: what an outside agent with a key of its own (`hqp_`) may use. The notes
    /// key less the tools that only make noise for it, plus the reads it needs to see who holds
    /// what and where a note came from.
    KeyAgent,
    /// A launched agent's own session token: its team's task threads, roster and sessions.
    KeySession,
    /// An agent the owner runs by hand in a desktop pane: the roster and its space.
    KeyDesktopSession,
    // Approval and taint.
    /// A caller inside an HQ-spawned session may not use it: it rewrites HQ's own settings.
    MarkedDenied,
    /// A connector call waits for the owner's approval before the tool runs.
    ConnectorConfirm,
    /// Writes a note: the gateway checks its path arguments against the folders HQ keeps private.
    VaultWrite,
    /// What it returns is text from outside (a page, a file, a log, a note): a session that read it
    /// is tainted.
    UntrustedSource,
    /// Zone B: changes things and always waits for the owner's one tap.
    ZoneB,
    /// Zone C: changes HQ itself and waits for the owner's tap, on the owner's own turn only.
    ZoneC,
    /// Sends a document out of the vault: its approval card names the destination.
    Export,
    /// Counts toward the "you approved this N times, allow it?" nudge.
    Streak,
    /// A tool whose result carries URLs the session may later fetch without asking.
    SeenUrlSource,
    /// Files or changes a task or a reminder: refused when the turn only read untrusted text.
    TaskWrite,
    /// Starts or hands over work: in a tainted launch it is narrowed to the folder it names.
    NarrowedStart,
    /// A search whose result is the owner's own notes: a turn that only ran it is not tainted.
    OwnerResult,
    /// Never runs once a session is tainted, with no card to ask.
    TaintDenied,
    /// Starts or steers a watch on a session: refused on a turn the owner did not type.
    WatchStarting,
    /// Records a fact HQ inferred and may not take from untrusted text.
    InferredOnly,
    /// Answers a dialog a helper raised: not from a tainted turn.
    DialogAnswer,
    /// Refused to a tainted turn outright, since the owner could not tell what it would hand over.
    NoAskDenied,
    /// Sends something to a person or an outside account.
    Outward,
    /// A launched helper may call it through `hq_call` with no dialog. Always also `KeySession`,
    /// which the helper's own token already limits to its team and task. Left out, so they still
    /// ask: the tools that push work out or start more of it. `command_request` and
    /// `sandbox_request` are in because each raises its own card for the owner.
    OwnToolNoAsk,
    /// How the push notice describes the call: reads the owner's device.
    NoticeR0,
    /// How the push notice describes the call: changes something outside HQ, in reach of undo.
    NoticeR1,
    /// How the push notice describes the call: changes HQ itself.
    NoticeR3,
    // Who gets the tool.
    /// All a confined child agent may call: the tools its path limit actually binds, and its own
    /// children.
    ConfinedChild,
    /// A read-only child (the explorer role) never gets it: the tools that change a file and the
    /// ones that start more children. An opt-out, so a new tool stays in.
    ReadOnlyDenied,
    /// A skill tool: a call to it counts as the session using a skill.
    SkillTool,
    /// Only a weak session lists it.
    WeakOnly,
    /// A phone ships its full schema every turn; every other tool is loaded with `tool_search`.
    EagerPhone,
    /// Survives the weak-session profile filter whatever its `tool_policy`. The weak tier is a
    /// token optimization, not a lobotomy: a relay turn that looked vault-shaped once lost shell and
    /// file access. An agent's explicit `deny_tools` still removes it.
    CapabilityFloor,
    /// Runs a change only with the owner-approval secret (`hq_tools::owner_attestation`), which the
    /// approval layer sets after the owner approves exactly that call. The tool refuses without it.
    OwnerAttested,
    /// Changes nothing anywhere: the gateway's `hq_read` runs only these, and a client that
    /// honours `readOnlyHint` (ChatGPT, Gemini) runs them without asking. The server enforces it,
    /// so the hint is never taken on trust.
    ReadOnly,
}

impl Trait {
    /// Every trait, in declaration order.
    pub const ALL: &'static [Trait] = &[
        Trait::KeyRead,
        Trait::KeyPresence,
        Trait::KeyHandoff,
        Trait::KeyTasks,
        Trait::KeyNotes,
        Trait::KeyAgent,
        Trait::KeySession,
        Trait::KeyDesktopSession,
        Trait::MarkedDenied,
        Trait::ConnectorConfirm,
        Trait::VaultWrite,
        Trait::UntrustedSource,
        Trait::ZoneB,
        Trait::ZoneC,
        Trait::Export,
        Trait::Streak,
        Trait::SeenUrlSource,
        Trait::TaskWrite,
        Trait::NarrowedStart,
        Trait::OwnerResult,
        Trait::TaintDenied,
        Trait::WatchStarting,
        Trait::InferredOnly,
        Trait::DialogAnswer,
        Trait::NoAskDenied,
        Trait::Outward,
        Trait::OwnToolNoAsk,
        Trait::NoticeR0,
        Trait::NoticeR1,
        Trait::NoticeR3,
        Trait::ConfinedChild,
        Trait::ReadOnlyDenied,
        Trait::SkillTool,
        Trait::WeakOnly,
        Trait::EagerPhone,
        Trait::CapabilityFloor,
        Trait::OwnerAttested,
        Trait::ReadOnly,
    ];

    /// The trait as one word in snake case (`UntrustedSource` is `untrusted_source`), for output a
    /// person reads.
    pub fn label(self) -> String {
        let mut out = String::new();
        for (i, c) in format!("{self:?}").chars().enumerate() {
            if c.is_ascii_uppercase() && i > 0 {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        }
        out
    }

    fn bit(self) -> u64 {
        1u64 << (self as u8)
    }
}

/// The traits of one tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TraitSet(u64);

impl TraitSet {
    pub fn contains(self, t: Trait) -> bool {
        self.0 & t.bit() != 0
    }

    /// The traits in declaration order.
    pub fn iter(self) -> impl Iterator<Item = Trait> {
        Trait::ALL
            .iter()
            .copied()
            .filter(move |t| self.contains(*t))
    }
}

/// Every row: a tool name and the traits it carries, grouped by what the tool is.
pub fn table() -> &'static [(&'static str, &'static [Trait])] {
    table::TABLE
}

struct Index {
    by_name: HashMap<&'static str, TraitSet>,
    by_trait: Vec<Vec<&'static str>>,
}

fn index() -> &'static Index {
    static INDEX: OnceLock<Index> = OnceLock::new();
    INDEX.get_or_init(|| {
        let mut by_name = HashMap::new();
        let mut by_trait = vec![Vec::new(); Trait::ALL.len()];
        for (name, traits) in table::TABLE {
            let set = TraitSet(traits.iter().fold(0, |acc, t| acc | t.bit()));
            by_name.insert(*name, set);
            for t in *traits {
                by_trait[*t as usize].push(*name);
            }
        }
        Index { by_name, by_trait }
    })
}

/// The traits `name` declares, or `None` when it has no row.
pub fn traits_of(name: &str) -> Option<TraitSet> {
    index().by_name.get(name).copied()
}

/// Whether `name` has a row at all.
pub fn declared(name: &str) -> bool {
    index().by_name.contains_key(name)
}

/// Whether `name` carries `t`. A tool with no row carries nothing.
pub fn has(name: &str, t: Trait) -> bool {
    traits_of(name).is_some_and(|set| set.contains(t))
}

/// Every tool that carries `t`, in table order: the list a policy used to keep by hand.
pub fn names(t: Trait) -> &'static [&'static str] {
    &index().by_trait[t as usize]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_has_one_row_and_no_trait_twice() {
        let mut seen = std::collections::HashSet::new();
        for (name, traits) in table() {
            assert!(seen.insert(*name), "{name} has two rows");
            let mut own = std::collections::HashSet::new();
            for t in *traits {
                assert!(own.insert(*t), "{name} lists {t:?} twice");
            }
        }
    }

    /// The agent profile is the notes key with a few reads added and a few noisy tools left out,
    /// and nothing else: a tool reaching an outside agent that the notes key does not has to be a
    /// read-only one, the task link (which writes nothing but a pointer), or `vault_bulk`, which
    /// the owner settled on for this profile: previewed first, and undone in one call.
    #[test]
    fn the_agent_profile_is_the_notes_key_less_noise_plus_reads() {
        let left_out = [
            "harness_session_logs",
            "harness_session_events",
            "history_restore",
            "session_search",
        ];
        let added = [
            "task_link_add",
            "task_history",
            "task_activity",
            "note_provenance",
            "vault_batch_read",
            "vault_bulk",
            // How a machine or a phone is. Neither answers an outside agent until the owner has
            // tapped a card for that machine (`device_state/access.rs`), so neither is ReadOnly
            // and neither is on the read key.
            "device_state",
            "device_apps",
            // The summary of one topic of the chat; the tool refuses outside agents its messages.
            "topic_read",
            // Design work, the owner's way of getting screens and diagrams from any of their
            // agents. `canvas` writes design notes and obeys the folder rules (`VaultWrite`).
            "canvas",
            "canvas_look",
            // Options compared before building or buying: measurements, quantities and costs in a
            // design note, under the same folder rules (`VaultWrite`).
            "layout_study",
            // The owner's keys and sign-ins. Neither answers an outside agent until the owner has
            // tapped a card for that item (`hq_tools::lockbox::door`), and then it only looks.
            "github",
            "google",
            "lockbox",
            "lockbox_call",
            // A card for the owner to type a login or key into. Nothing is sent or received but names.
            "lockbox_request",
            // Where a credential stands in a file, masked. The value moves to the Lockbox on a card.
            "lockbox_from_file",
            // A browser HQ runs for a test. It starts only on the owner's card for that very run.
            "test_browser",
            // The shared list of one app test: areas, bugs and second tries. It drives no browser.
            "app_test",
            // Text for the owner to copy on another device. Nothing can be read back.
            "send_to_devices",
            // What one agent warns the next about. An agent with its own key is who it is for.
            "trail_marks",
            // The owner's screens. Nothing is seen or touched before a card that names the agent.
            "computer_screen",
            // Full control of named computers for a named agent, on the owner's card (the owner's choice,
            // 2026-12-29). Nothing runs before it.
            "full_pass",
        ];
        for name in names(Trait::KeyNotes) {
            assert_eq!(
                has(name, Trait::KeyAgent),
                !left_out.contains(name),
                "{name}: the agent profile and the notes key differ without a reason"
            );
        }
        for name in names(Trait::KeyAgent) {
            assert!(
                has(name, Trait::KeyNotes) || added.contains(name),
                "{name} is on the agent profile without a reason"
            );
        }
        for name in ["device_state", "device_apps"] {
            assert!(
                !has(name, Trait::ReadOnly) && !has(name, Trait::KeyRead),
                "{name} can raise an owner card, so it is neither ReadOnly nor on the read key"
            );
        }
        for name in added {
            assert!(
                has(name, Trait::KeyAgent),
                "{name} should be on the agent profile"
            );
            assert!(
                !has(name, Trait::KeyNotes),
                "{name} is now on notes: update this test"
            );
        }
        for name in names(Trait::KeyTasks) {
            assert!(has(name, Trait::KeyAgent), "agent lost {name} from tasks");
        }
        // Nothing the owner must approve, nothing that starts or reaches outside HQ. The two that use
        // the owner's keys can do both for HQ itself; for an agent's key they refuse every call that
        // sends, shares, changes or deletes (`hq-mcp/tests/lockbox_from_outside.rs`).
        let refuses_outsiders = ["github", "google", "lockbox_call"];
        for name in names(Trait::KeyAgent) {
            if refuses_outsiders.contains(name) {
                assert!(has(name, Trait::OwnerAttested), "{name}");
                continue;
            }
            for t in [
                Trait::ZoneB,
                Trait::ZoneC,
                Trait::ConnectorConfirm,
                Trait::Outward,
            ] {
                assert!(!has(name, t), "{name} is on the agent profile but is {t:?}");
            }
        }
    }

    /// `hq_read` runs these without asking and ChatGPT or Gemini will too, so a row that also
    /// writes, sends, starts or asks for approval is a mistake in the table.
    #[test]
    fn a_read_only_tool_changes_nothing() {
        let changes = [
            Trait::VaultWrite,
            Trait::TaskWrite,
            Trait::ZoneB,
            Trait::ZoneC,
            Trait::ConnectorConfirm,
            Trait::Outward,
            Trait::Export,
            Trait::NarrowedStart,
            Trait::WatchStarting,
            Trait::InferredOnly,
            Trait::DialogAnswer,
            Trait::ReadOnlyDenied,
            Trait::OwnerAttested,
        ];
        let reads = names(Trait::ReadOnly);
        assert!(reads.len() >= 30, "the read-only list shrank: {reads:?}");
        for name in reads {
            for t in changes {
                assert!(!has(name, t), "{name} is read-only but also {t:?}");
            }
        }
        // Everything the read key reaches is read-only: that is what the key is for.
        for name in names(Trait::KeyRead) {
            assert!(
                has(name, Trait::ReadOnly),
                "{name} is on the read key but not ReadOnly"
            );
        }
    }

    #[test]
    fn all_lists_every_variant_once_in_discriminant_order() {
        for (i, t) in Trait::ALL.iter().enumerate() {
            assert_eq!(*t as usize, i, "{t:?} is out of order in Trait::ALL");
        }
        assert!(Trait::ALL.len() <= 64);
    }

    #[test]
    fn a_label_is_the_variant_in_snake_case() {
        assert_eq!(Trait::UntrustedSource.label(), "untrusted_source");
        assert_eq!(Trait::KeyRead.label(), "key_read");
        assert_eq!(Trait::NoticeR0.label(), "notice_r0");
    }

    #[test]
    fn lookups_follow_the_rows() {
        assert!(has("web_fetch", Trait::UntrustedSource));
        assert!(!has("vault_list", Trait::ZoneB));
        assert!(!has("no_such_tool", Trait::KeyRead));
        assert!(declared("vault_list"));
        assert!(!declared("no_such_tool"));
        assert!(names(Trait::ZoneC).contains(&"config_edit"));
    }
}
