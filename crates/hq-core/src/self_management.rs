//! Which tools change HQ itself, and which kinds of turn may have them.
//!
//! This is the one place that says it. The tool list of a chat turn, the per-turn denials of the
//! web server, the owner approval zones and the connector's confirm list all read it or are
//! checked against it by a test, so a new self-management tool cannot be added to one list and
//! forgotten in another.
//!
//! The rule is about provenance, never about a role or about the words of a message: a tool
//! that changes HQ is listed only on a turn the owner typed. A turn that is automated, answers
//! an outside question or belongs to a helper does not have it, and says so
//! (see [`withheld_note`]). On the owner's own typed turn a change still waits for the owner's
//! approval card; that part lives in `hq_agent::governance`.

/// Who is behind a turn. Set by the runtime, never by the model.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Provenance {
    /// The owner typed (or spoke) this turn in their own chat.
    #[default]
    OwnerTyped,
    /// HQ started the turn itself: a driver or follow-up turn, a watch, a daemon task.
    Automated,
    /// A question another program asked HQ (`hq_ask`, the connector).
    Ask,
    /// A helper HQ started from a chat.
    SubAgent,
}

impl Provenance {
    /// Why a tool is withheld on this kind of turn, in words for the model.
    pub fn reason(self) -> &'static str {
        match self {
            Provenance::OwnerTyped => "the owner typed this turn",
            Provenance::Automated => "this is an automated turn",
            Provenance::Ask => "this turn answers a question from outside the chat",
            Provenance::SubAgent => "this is a helper's turn",
        }
    }
}

/// What a tool does to HQ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// Reads HQ's own settings or catalogue. Never asks the owner.
    Read,
    /// Changes how HQ behaves, what it runs on, or what it may do. Waits for the owner's card.
    Change,
}

/// One tool that changes or reveals HQ itself.
#[derive(Debug, Clone, Copy)]
pub struct Entry {
    pub tool: &'static str,
    pub class: Class,
    /// Turns on which the tool is not listed, whatever the model asks for.
    pub withheld_on: &'static [Provenance],
    /// Whether HQ's own chat has the tool at all. A tool only the MCP server offers is still in the
    /// table, so the same rule covers the calls the connector and spawned sessions make.
    pub in_chat: bool,
    /// Where the owner gets it instead, in a few words.
    pub instead: &'static str,
}

use Provenance::{Ask, Automated, SubAgent};

/// Every provenance but the owner's own typed turn.
const NOT_TYPED: &[Provenance] = &[Automated, Ask, SubAgent];

/// Every tool that changes HQ itself, or reads the part of it only the owner sees.
pub const TOOLS: &[Entry] = &[
    Entry {
        tool: "model_switch",
        class: Class::Change,
        withheld_on: NOT_TYPED,
        in_chat: true,
        instead: "ask in the main chat to switch the model",
    },
    Entry {
        tool: "copilot_models",
        class: Class::Read,
        withheld_on: &[],
        in_chat: true,
        instead: "ask in the main chat which models are available",
    },
    // Shows a card and changes nothing: the owner's tap on the card is what changes a setting. It
    // is still withheld from a turn nobody typed, so only the owner's own chat can put one up.
    Entry {
        tool: "settings_show",
        class: Class::Read,
        withheld_on: NOT_TYPED,
        in_chat: true,
        instead: "ask in the main chat what you can change",
    },
    // Puts the owner's saved signature on a file, so only their own typed turn has it.
    Entry {
        tool: "pdf_sign",
        class: Class::Read,
        withheld_on: NOT_TYPED,
        in_chat: true,
        instead: "ask in the main chat to sign it",
    },
    // Says where the owner's passwords stand in their files, and files cards in HQ's own name. Helpers
    // and outside agents have a narrower one over MCP, whose cards name them.
    Entry {
        tool: "lockbox_from_file",
        class: Class::Read,
        withheld_on: NOT_TYPED,
        in_chat: true,
        instead: "ask in the main chat to look for passwords in files",
    },
    Entry {
        tool: "task_lifecycle_set",
        class: Class::Change,
        withheld_on: NOT_TYPED,
        in_chat: true,
        instead: "ask in the main chat to change how tasks are claimed and closed",
    },
    Entry {
        tool: "config_edit",
        class: Class::Change,
        withheld_on: NOT_TYPED,
        in_chat: true,
        instead: "ask in the main chat to change a setting",
    },
    Entry {
        tool: "remote_mcp_add",
        class: Class::Change,
        withheld_on: NOT_TYPED,
        in_chat: true,
        instead: "ask in the main chat to connect an MCP server",
    },
    Entry {
        tool: "remote_mcp_remove",
        class: Class::Change,
        withheld_on: NOT_TYPED,
        in_chat: true,
        instead: "ask in the main chat to remove an MCP server",
    },
    Entry {
        tool: "my_tool",
        class: Class::Change,
        withheld_on: NOT_TYPED,
        in_chat: true,
        instead: "ask in the main chat to run or make a tool",
    },
    Entry {
        tool: "host_add",
        class: Class::Change,
        withheld_on: NOT_TYPED,
        in_chat: true,
        instead: "ask in the main chat to add a computer",
    },
    Entry {
        tool: "self_update_install",
        class: Class::Change,
        withheld_on: NOT_TYPED,
        in_chat: true,
        instead: "ask in the main chat to update HQ",
    },
    Entry {
        tool: "self_update_rollback",
        class: Class::Change,
        withheld_on: NOT_TYPED,
        in_chat: true,
        instead: "ask in the main chat to roll HQ back",
    },
    Entry {
        tool: "host_update",
        class: Class::Change,
        withheld_on: NOT_TYPED,
        in_chat: true,
        instead: "ask in the main chat to update a computer's host",
    },
    Entry {
        tool: "host_clean",
        class: Class::Change,
        withheld_on: NOT_TYPED,
        in_chat: true,
        instead: "ask in the main chat to clean up a computer's disk",
    },
    Entry {
        tool: "kibiina_circle",
        class: Class::Change,
        withheld_on: NOT_TYPED,
        in_chat: true,
        instead: "ask in the main chat to change the Kibiina circle",
    },
    Entry {
        tool: "host_fix",
        class: Class::Change,
        withheld_on: NOT_TYPED,
        in_chat: true,
        instead: "ask in the main chat to fix something on a computer",
    },
    Entry {
        tool: "host_undo",
        class: Class::Change,
        withheld_on: NOT_TYPED,
        in_chat: true,
        instead: "ask in the main chat to put back what a command changed",
    },
    Entry {
        tool: "desktop_mod",
        class: Class::Change,
        withheld_on: NOT_TYPED,
        in_chat: true,
        instead: "ask in the main chat to change the desktop window",
    },
    Entry {
        tool: "job_card",
        class: Class::Change,
        // Not withheld from the turn the owner's answer started (listed as `Automated`): it must
        // be able to run the one card the owner approved. A watch or drive turn is refused by
        // governance (`job_card_refusal`), and a tainted chat is refused at run time.
        withheld_on: &[SubAgent, Ask],
        in_chat: true,
        instead: "ask in the main chat to start a job card",
    },
    Entry {
        tool: "charter",
        class: Class::Change,
        // Like a job card: the turn the owner's answer started must run the one charter the owner
        // approved. A watch or drive turn is refused by governance (`job_card_refusal`), and a
        // tainted chat is refused at run time.
        withheld_on: &[SubAgent, Ask],
        in_chat: true,
        instead: "ask in the main chat to start a charter",
    },
    Entry {
        tool: "phone_adb",
        class: Class::Change,
        withheld_on: NOT_TYPED,
        in_chat: true,
        instead: "ask in the main chat to change your phone through USB debugging",
    },
    Entry {
        tool: "phone_hotspot",
        class: Class::Change,
        withheld_on: NOT_TYPED,
        in_chat: true,
        instead: "ask in the main chat to switch your phone's hotspot",
    },
    Entry {
        tool: "e2e",
        class: Class::Change,
        withheld_on: NOT_TYPED,
        in_chat: true,
        instead: "ask in the main chat to test one of your apps in a browser",
    },
    // Reading and tab management never ask for a card; `grant`, an upload and a step marked
    // sensitive do (`hq_tools::browser::needs_owner_card`). It is withheld from a turn nobody
    // typed, so a helper, a watch or a connector cannot reach the owner's Chrome.
    Entry {
        tool: "browser",
        class: Class::Read,
        withheld_on: NOT_TYPED,
        in_chat: true,
        instead: "ask in the main chat to read or manage a tab in your Chrome",
    },
    Entry {
        tool: "helper_setup",
        class: Class::Change,
        withheld_on: NOT_TYPED,
        in_chat: true,
        instead: "ask in the main chat to set up a coding helper",
    },
    // These three stay listed on an automated turn so the model can say why a call was refused;
    // governance refuses the call itself there (`unasked_denial_for`).
    Entry {
        tool: "skill_manage",
        class: Class::Change,
        withheld_on: &[Ask],
        in_chat: true,
        instead: "ask in the main chat to change a skill",
    },
    Entry {
        tool: "slash_command_manage",
        class: Class::Change,
        withheld_on: &[Ask],
        in_chat: true,
        instead: "ask in the main chat to change a command",
    },
    Entry {
        tool: "routine",
        class: Class::Change,
        withheld_on: NOT_TYPED,
        in_chat: true,
        instead: "ask in the main chat to set up a routine",
    },
    Entry {
        tool: "watch_create",
        class: Class::Change,
        withheld_on: &[Ask],
        in_chat: true,
        instead: "ask in the main chat to set up a watch",
    },
];

/// The entry for `tool`, if it changes or reveals HQ itself.
pub fn entry(tool: &str) -> Option<&'static Entry> {
    TOOLS.iter().find(|e| e.tool == tool)
}

/// Whether `tool` is withheld on a turn with this provenance.
pub fn is_withheld(tool: &str, on: Provenance) -> bool {
    entry(tool).is_some_and(|e| e.withheld_on.contains(&on))
}

/// The tools withheld on a turn with this provenance, for a per-turn deny list.
pub fn withheld_names(on: Provenance) -> Vec<&'static str> {
    TOOLS
        .iter()
        .filter(|e| e.withheld_on.contains(&on))
        .map(|e| e.tool)
        .collect()
}

/// One line for the model's per-turn note naming what this turn does not have and where the owner
/// gets it instead, or `None` when nothing is withheld. Built from this table and the kind of
/// turn alone: nothing about what the owner has used or asked for, so it is no adoption data.
pub fn withheld_note(on: Provenance) -> Option<String> {
    let names: Vec<&str> = TOOLS
        .iter()
        .filter(|e| e.in_chat && e.class == Class::Change && e.withheld_on.contains(&on))
        .map(|e| e.tool)
        .collect();
    if names.is_empty() {
        return None;
    }
    Some(format!(
        "Not available on this turn ({}): {}. They change HQ itself, so only the owner's own typed \
         turn has them. If one is needed, say what and why in your reply; the owner can ask for it \
         in the main chat.",
        on.reason(),
        names.join(", ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_owners_typed_turn_withholds_nothing() {
        assert!(withheld_names(Provenance::OwnerTyped).is_empty());
        assert!(withheld_note(Provenance::OwnerTyped).is_none());
        for e in TOOLS {
            assert!(
                !e.withheld_on.contains(&Provenance::OwnerTyped),
                "{}",
                e.tool
            );
        }
    }

    #[test]
    fn every_change_tool_that_asks_is_withheld_from_a_turn_nobody_typed() {
        for e in TOOLS.iter().filter(|e| e.class == Class::Change) {
            if e.withheld_on.is_empty() {
                continue;
            }
            // These write what HQ loads or runs later. Elsewhere they wait on a card; an ask turn
            // has no card to put them on, so there they are withheld and nowhere else.
            if ["skill_manage", "slash_command_manage", "watch_create"].contains(&e.tool) {
                assert_eq!(e.withheld_on, [Provenance::Ask], "{}", e.tool);
                continue;
            }
            for p in [Provenance::Automated, Provenance::Ask, Provenance::SubAgent] {
                // The turn the owner's answer starts is `Automated` too, and must run the one card
                // the owner approved; governance refuses a watch or drive turn (`job_card_refusal`).
                if (e.tool == "job_card" || e.tool == "charter") && p == Provenance::Automated {
                    continue;
                }
                assert!(e.withheld_on.contains(&p), "{} on {p:?}", e.tool);
            }
        }
    }

    #[test]
    fn names_are_unique_and_the_note_names_only_what_the_chat_has() {
        let mut seen = std::collections::HashSet::new();
        for e in TOOLS {
            assert!(seen.insert(e.tool), "duplicate {}", e.tool);
        }
        let note = withheld_note(Provenance::Automated).unwrap();
        assert!(note.contains("task_lifecycle_set") && note.contains("model_switch"));
        assert!(note.contains("automated turn"));
    }

    #[test]
    fn lookups_follow_the_table() {
        assert!(is_withheld("task_lifecycle_set", Provenance::Ask));
        assert!(!is_withheld("task_lifecycle_set", Provenance::OwnerTyped));
        assert!(!is_withheld("vault_search", Provenance::Ask));
        assert!(!withheld_names(Provenance::Ask).contains(&"copilot_models"));
        assert!(!withheld_names(Provenance::Automated).contains(&"copilot_models"));
    }
}
