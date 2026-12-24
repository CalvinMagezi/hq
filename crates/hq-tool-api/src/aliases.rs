//! Tool names that were renamed or merged, kept for one release.
//!
//! A helper that was started before an update, a skill a person wrote last month and a chat that
//! quotes an old call still use the old name. The MCP gateway turns an old name into the new one
//! before it checks any list, so every allowlist, approval rule and taint rule only ever sees the
//! current name. The old names are not registered, so no catalogue, search or `hq_discover`
//! answer shows them.
//!
//! Remove an entry one release after it ships. A name that is gone for good and has no direct
//! replacement goes in [`RETIRED`], which explains what to use instead.

use serde_json::Value;

/// One renamed or merged tool.
pub struct ToolAlias {
    /// The name callers used to send.
    pub old: &'static str,
    /// The tool that answers it now.
    pub new: &'static str,
    /// Arguments the old name implied, set when the caller did not send them. A merged tool
    /// (`lane_quotas` became the `lanes` view of `allowance`) needs this to keep its meaning.
    pub preset: &'static [(&'static str, &'static str)],
    /// Arguments the new tool calls something else, as `(old, new)`.
    pub moved: &'static [(&'static str, &'static str)],
}

const fn renamed(old: &'static str, new: &'static str) -> ToolAlias {
    ToolAlias {
        old,
        new,
        preset: &[],
        moved: &[],
    }
}

/// Every alias in force. Names are unique, and no `new` is itself an `old`.
pub const ALIASES: &[ToolAlias] = &[
    renamed("agent_message_send", "session_message_send"),
    renamed("harness_session_handoff", "work_intake"),
    renamed("harness_session_handover", "helper_handover"),
    renamed("context_ask_hq", "context_find"),
    ToolAlias {
        old: "vault_find",
        new: "find",
        preset: &[],
        moved: &[("topic", "query")],
    },
    ToolAlias {
        old: "lane_quotas",
        new: "allowance",
        preset: &[("view", "lanes")],
        moved: &[],
    },
    ToolAlias {
        old: "copilot_credits",
        new: "allowance",
        preset: &[("view", "copilot")],
        moved: &[],
    },
    ToolAlias {
        old: "budget_status",
        new: "allowance",
        preset: &[("view", "spend")],
        moved: &[],
    },
];

/// Tools that no longer exist, with the sentence a caller gets instead of "unknown tool".
pub const RETIRED: &[(&str, &str)] = &[
    (
        "agent_send_message",
        "the vault mailbox no longer carries agent mail. Message a helper or its lead with \
         session_message_send, and the owner with notify_owner",
    ),
    (
        "agent_read_inbox",
        "the vault mailbox no longer carries agent mail. Messages to a session arrive in its \
         task thread: read it with task_comment_list",
    ),
];

/// The alias for `name`, when `name` is an old name.
pub fn alias_for(name: &str) -> Option<&'static ToolAlias> {
    ALIASES.iter().find(|a| a.old == name)
}

/// The current name for `name`: itself, or what an old name became.
pub fn canonical(name: &str) -> &str {
    alias_for(name).map_or(name, |a| a.new)
}

/// Fill in the arguments an old name implied and move the ones now called something else. A
/// value the caller sent under the new name is never replaced. Does nothing for a call that is
/// not an object.
pub fn apply_preset(alias: &ToolAlias, args: &mut Value) {
    let Some(map) = args.as_object_mut() else {
        return;
    };
    for (old, new) in alias.moved {
        if let Some(value) = map.remove(*old) {
            map.entry(*new).or_insert(value);
        }
    }
    for (key, value) in alias.preset {
        map.entry(*key)
            .or_insert_with(|| Value::String((*value).to_string()));
    }
}

/// Why a retired tool is gone, when `name` is one.
pub fn retired_reason(name: &str) -> Option<&'static str> {
    RETIRED
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, why)| *why)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_old_name_resolves_and_a_current_name_does_not_move() {
        assert_eq!(canonical("agent_message_send"), "session_message_send");
        assert_eq!(canonical("session_message_send"), "session_message_send");
        assert_eq!(canonical("vault_read"), "vault_read");
    }

    #[test]
    fn the_table_is_consistent() {
        for (i, a) in ALIASES.iter().enumerate() {
            assert!(
                ALIASES.iter().all(|b| b.old != a.new),
                "{} -> {} chains through another alias",
                a.old,
                a.new
            );
            assert!(
                ALIASES[i + 1..].iter().all(|b| b.old != a.old),
                "{} is listed twice",
                a.old
            );
            assert!(
                retired_reason(a.old).is_none(),
                "{} is both renamed and retired",
                a.old
            );
        }
    }

    #[test]
    fn a_merged_tool_keeps_its_meaning_through_the_preset() {
        let alias = alias_for("lane_quotas").unwrap();
        let mut args = json!({ "host": "mac" });
        apply_preset(alias, &mut args);
        assert_eq!(args, json!({ "host": "mac", "view": "lanes" }));
    }

    #[test]
    fn a_preset_never_overrides_what_the_caller_sent() {
        let alias = alias_for("lane_quotas").unwrap();
        let mut args = json!({ "view": "copilot" });
        apply_preset(alias, &mut args);
        assert_eq!(args["view"], "copilot");
    }

    #[test]
    fn an_argument_that_was_renamed_moves_to_its_new_name() {
        let alias = alias_for("vault_find").unwrap();
        let mut args = json!({ "topic": "pump", "limit": 2 });
        apply_preset(alias, &mut args);
        assert_eq!(args, json!({ "query": "pump", "limit": 2 }));
    }

    #[test]
    fn a_call_that_is_not_an_object_is_left_alone() {
        let alias = alias_for("lane_quotas").unwrap();
        let mut args = json!("text");
        apply_preset(alias, &mut args);
        assert_eq!(args, json!("text"));
    }

    #[test]
    fn a_retired_tool_says_what_to_use() {
        assert!(
            retired_reason("agent_send_message")
                .unwrap()
                .contains("notify_owner")
        );
        assert!(retired_reason("vault_read").is_none());
    }
}
