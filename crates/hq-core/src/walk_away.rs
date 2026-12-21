//! Walk-away mode: a time-boxed, owner-wide charter (`crate::charter`, `docs/security/WALK_AWAY.md`).
//!
//! The owner turns it on for a stretch ("go, for 3 hours") and puts the phone down. While it is on,
//! HQ carries on without asking inside the work the owner already gave it: his project folders, his
//! tasks and the helpers HQ started for them. It is one charter row under the synthetic scope
//! [`SCOPE`], so it travels the same gate as any charter (`hq_agent::governance::charter_cover`),
//! with these differences, all decided in `hq_core::charter`:
//!
//! - it reaches every task and every project folder (`work_folder`), not a list,
//! - a branch that is not a default or release branch may be pushed, rebased and force-pushed,
//! - HQ's own reversible settings are covered ([`reversible_self_tool`]),
//! - it lasts at most [`MAX_HOURS`] hours, never ends for a quiet spell, and ends by itself.
//!
//! The floor (`charter::Floor`) is unchanged and is checked before everything else, so money,
//! messages under the owner's name, merges and default-branch pushes, deploys and publishes,
//! HQ's own security, deletes outside a worktree and anything outside text asked for still ask.
//! Nothing here reads the clock or a database.

/// The charter scope of walk-away mode. A chat's own charter has a `web:<thread>` scope; this one
/// belongs to the owner, so the gate looks it up for every chat.
pub const SCOPE: &str = "walk-away";
/// The longest a walk-away may be left to run in one go, in hours. It is never open-ended.
pub const MAX_HOURS: i64 = 24;
/// Helpers at once while walking away (the ceiling of `agent_host.max_live_helpers`).
pub const HELPERS: i64 = 20;
/// What the +1 h button adds, in seconds.
pub const EXTEND_SECS: i64 = 3600;
/// The shortest stretch worth asking for, in minutes.
pub const MIN_MINUTES: i64 = 5;

/// The one-line note the owner may add (what the work is) is clamped to this many characters.
pub const MAX_NOTE_CHARS: usize = 200;

/// What still asks while walking away, in the words the sheet shows: the hard floor, one line each
/// (the same list as `charter::Floor`, in the owner's terms). Each is something that cannot be
/// undone or that speaks for the owner.
pub const FLOOR_LINES: [&str; 7] = [
    "Spending money or raising a limit",
    "Messages, mails or posts to other people in your name",
    "Production deploys, store or package publishes, releases",
    "Merges, and pushes to main or a release branch",
    "Changes to HQ's own security: keys, logins, sandbox, approval rules, new tools or builds",
    "Permanent deletes outside a project folder, and bulk vault deletes",
    "Anything a web page, mail or file asked for beyond the work you gave",
];

/// The tools that change only HQ's own reversible settings: the model, skills, slash commands,
/// routines and job cards. Walk-away covers them; every other self-changing tool (`config_edit`,
/// hosts, MCP servers, keys, updates, the charter itself) stays on the floor.
pub fn reversible_self_tool(tool: &str) -> bool {
    matches!(
        tool,
        "model_switch" | "skill_manage" | "slash_command_manage" | "routine" | "job_card"
    )
}

/// The seconds a walk-away of `minutes` lasts, or why it cannot be that long.
pub fn duration_secs(minutes: i64) -> Result<i64, String> {
    if !(MIN_MINUTES..=MAX_HOURS * 60).contains(&minutes) {
        return Err(format!(
            "a walk-away lasts between {MIN_MINUTES} minutes and {MAX_HOURS} hours"
        ));
    }
    Ok(minutes * 60)
}

/// How long is left after `extra` more seconds, capped so it never reads as more than
/// [`MAX_HOURS`] from `now`. `ends_at` and `now` are unix seconds.
pub fn extended_end(ends_at: i64, now: i64, extra: i64) -> i64 {
    (ends_at + extra).min(now + MAX_HOURS * 3600)
}

/// A note trimmed to one line and the limit, or `None` when it says nothing.
pub fn clean_note(note: &str) -> Option<String> {
    let line = note.split_whitespace().collect::<Vec<_>>().join(" ");
    let line: String = line.chars().take(MAX_NOTE_CHARS).collect();
    (!line.is_empty()).then_some(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_walk_away_is_never_open_ended() {
        assert!(duration_secs(4).is_err());
        assert_eq!(duration_secs(60), Ok(3600));
        assert_eq!(duration_secs(24 * 60), Ok(24 * 3600));
        assert!(duration_secs(24 * 60 + 1).is_err());
    }

    #[test]
    fn plus_one_hour_never_passes_twenty_four_hours_from_now() {
        let now = 1_000_000;
        assert_eq!(extended_end(now + 3600, now, EXTEND_SECS), now + 7200);
        assert_eq!(
            extended_end(now + 23 * 3600 + 1800, now, EXTEND_SECS),
            now + 24 * 3600
        );
    }

    #[test]
    fn only_reversible_settings_leave_the_floor() {
        for t in ["model_switch", "skill_manage", "routine", "job_card"] {
            assert!(reversible_self_tool(t), "{t}");
        }
        for t in [
            "config_edit",
            "host_add",
            "host_update",
            "remote_mcp_add",
            "self_update_install",
            "charter",
            "my_tool",
            "desktop_mod",
        ] {
            assert!(!reversible_self_tool(t), "{t}");
        }
    }

    #[test]
    fn the_note_is_one_short_line() {
        assert_eq!(clean_note("  finish\n #1468 "), Some("finish #1468".into()));
        assert_eq!(clean_note("   "), None);
        assert_eq!(clean_note(&"x".repeat(500)).unwrap().chars().count(), 200);
    }
}
