//! The owner's Skip permissions switch for the helpers of their own chats
//! (`docs/security/SKIP_PERMISSIONS.md`). A helper that would stop for the owner (a folder outside
//! its sandbox, a line its command policy leaves to them, a pull request, a merge) goes on instead.
//!
//! Only a helper the owner's chat started, or one that helper started in turn. One that came from a
//! connector, a question from another device or HQ's own dispatcher asks as it always did.
//! A question a helper has for the owner is still theirs to answer: it is no permission.

use super::*;
use crate::agent_host::PendingDialog;
use crate::skip_rules::{Verdict, judge_line, line_taps_a_phone, line_waits_on_open_computer};
use hq_core::command_policy::{Decision, Edits, Otherwise, Policy, Scripts};
use hq_core::config::AgentHostConfig;

/// The rule named in a helper's record for what the switch let through.
pub(super) const NOTE: &str = "the owner's Skip permissions was on";

/// Whether the switch is on and covers `session`. Any doubt is `false`.
pub fn covers(db: &Database, session: &str, now: i64) -> bool {
    hq_db::skip_permissions::is_on(db, now)
        && db
            .with_conn(|c| {
                let root = registry::tree_root(c, session)?;
                registry::get(c, &root)
            })
            .ok()
            .flatten()
            .is_some_and(|r| r.origin == registry::ORIGIN_USER)
}

/// [`covers`] at this moment.
pub(super) fn covers_now(db: &Database, session: &str) -> bool {
    covers(db, session, chrono::Utc::now().timestamp())
}

/// The rule named in a helper's record for what an opened computer let through.
pub(super) const OPENED_NOTE: &str = "the owner opened this computer to HQ";

/// Whether `session` runs on a computer the owner opened (`agent_host.open_hosts`) and belongs to
/// one of their own chats. It answers the helper's permission dialogs and nothing else: a merge
/// or a pull request is decided as before.
pub(super) fn on_opened_computer(db: &Database, session: &str, cfg: &AgentHostConfig) -> bool {
    db.with_conn(|c| {
        let root = registry::tree_root(c, session)?;
        Ok((registry::get(c, session)?, registry::get(c, &root)?))
    })
    .is_ok_and(|(own, root)| {
        own.is_some_and(|r| cfg.is_open(&r.host))
            && root.is_some_and(|r| r.origin == registry::ORIGIN_USER)
    })
}

/// What stands instead of `said` for a helper on an opened computer. Its policy's own yes and no
/// stand, so what the policy refuses is still refused with no card. What it would have left to
/// the owner goes on, unless it deletes, touches logins, pays, writes to people or taps the phone.
pub(super) fn opened_dialog(dialog: &PendingDialog, said: Option<Decision>) -> Option<Decision> {
    // A question is the owner's to answer, and a line that is not whole cannot be judged.
    if dialog.kind == "question" || dialog.command_is_cut() {
        return said;
    }
    let command = (dialog.kind == "command").then(|| dialog.command.as_deref().unwrap_or_default());
    let waits = |reason: &str| {
        Some(Decision::Escalate {
            reason: reason.into(),
        })
    };
    match (&said, command) {
        (Some(Decision::Deny { .. }), _) => said,
        (Some(Decision::Allow { .. }), Some(c)) if line_taps_a_phone(c) => {
            waits("it taps the phone by hand, past the guard on money apps")
        }
        (Some(Decision::Allow { .. }), _) => said,
        (_, Some(c)) if c.trim().is_empty() => said,
        (_, Some(c)) if line_waits_on_open_computer(c) => {
            waits("it deletes, touches saved logins or taps the phone by hand")
        }
        (_, Some(c)) => Some(match line(c) {
            Decision::Allow { .. } => Decision::Allow {
                rule: OPENED_NOTE.into(),
            },
            other => other,
        }),
        (_, None) => Some(Decision::Allow {
            rule: OPENED_NOTE.into(),
        }),
    }
}

/// What the switch says about one command line.
pub(super) fn line(command: &str) -> Decision {
    match judge_line(command) {
        Verdict::Run => Decision::Allow { rule: NOTE.into() },
        Verdict::Hold(step) => Decision::Escalate {
            reason: step.note().into(),
        },
        Verdict::Refuse(why) => Decision::Deny { rule: why.into() },
    }
}

/// What stands instead of `said`, its policy's word on a dialog a covered helper stopped at. A
/// helper started to only read (a reviewer) keeps what its policy refuses: that is its job, not a
/// question for the owner. `None` for a question, which no switch answers.
pub(super) fn dialog(
    policy: &Policy,
    dialog: &PendingDialog,
    said: Option<Decision>,
) -> Option<Decision> {
    if dialog.kind == "question" {
        return said;
    }
    if policy.edits == Edits::Deny && matches!(said, Some(Decision::Deny { .. })) {
        return said;
    }
    Some(match dialog.kind.as_str() {
        "command" => line(dialog.command.as_deref().unwrap_or_default()),
        _ => Decision::Allow { rule: NOTE.into() },
    })
}

/// The policy a covered helper with none of its own is answered under while the switch is on. It
/// decides nothing by itself: [`dialog`] does.
pub fn stand_in() -> Policy {
    Policy {
        name: "skip permissions".into(),
        allow: Vec::new(),
        deny: Vec::new(),
        in_folder: Vec::new(),
        otherwise: Otherwise::Escalate,
        scripts: Scripts::Escalate,
        edits: Edits::Folder,
        approved: Vec::new(),
    }
}

#[cfg(test)]
mod tests;
