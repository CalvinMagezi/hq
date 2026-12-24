//! The wider answers on an approval card: "allow this folder", "allow this kind here" and "always
//! allow this here". What each one grants is read from the call the card quotes, never from the
//! request, and is granted by the owner's answer route alone (`notifications_api`).

use hq_db::approval_rules::RuleKey;

/// Allow this call and the folder it works in, for this chat (eight hours).
pub(crate) const ALLOW_FOLDER_ACTION: &str = "approve_folder";
/// Allow this call and this kind of command on that computer and folder, for this chat (eight hours).
pub(crate) const ALLOW_PATTERN_ACTION: &str = "approve_pattern";
/// Allow this call and make the rule the card offered: this shape to this destination in this
/// project, until nobody uses it for a month (`approval_rules_api`).
pub(crate) const ALLOW_RULE_ACTION: &str = "approve_rule";

/// What one wider answer would grant.
#[derive(Debug)]
pub(crate) enum Standing {
    Folder {
        scope: String,
        root: String,
    },
    Kind {
        scope: String,
        host: String,
        cwd: String,
        kind: String,
    },
    Rule(RuleKey),
}

impl Standing {
    /// The words for it in a message to the owner.
    pub(crate) fn what(&self) -> &'static str {
        match self {
            Self::Folder { .. } => "the allow for this folder",
            Self::Kind { .. } => "the allow for this kind of command",
            Self::Rule(_) => "the rule",
        }
    }
}

/// What `action` on request `val_id` grants beyond the one call: `None` for a plain answer, or the
/// reason it cannot be granted.
pub(crate) fn wanted(
    db: &hq_db::Database,
    val_id: &str,
    action: &str,
) -> Result<Option<Standing>, String> {
    Ok(Some(match action {
        ALLOW_FOLDER_ACTION => {
            let (scope, root) = folder_to_allow(db, val_id)?;
            Standing::Folder { scope, root }
        }
        ALLOW_PATTERN_ACTION => {
            let (scope, host, cwd, kind) = pattern_to_allow(db, val_id)?;
            Standing::Kind {
                scope,
                host,
                cwd,
                kind,
            }
        }
        // The card must have offered it.
        ALLOW_RULE_ACTION => Standing::Rule(crate::approval_rules_api::rule_to_make(db, val_id)?),
        _ => return Ok(None),
    }))
}

/// Writes the grant. Doing it twice restarts its clock and adds nothing.
pub(crate) fn grant(db: &hq_db::Database, standing: &Standing) -> anyhow::Result<()> {
    match standing {
        Standing::Folder { scope, root } => hq_db::owner_folder_grants::grant(
            db,
            scope,
            root,
            hq_db::owner_folder_grants::DEFAULT_TTL_SECS,
        ),
        Standing::Kind {
            scope,
            host,
            cwd,
            kind,
        } => hq_db::owner_command_grants::grant(
            db,
            scope,
            host,
            cwd,
            kind,
            hq_db::owner_command_grants::DEFAULT_TTL_SECS,
        ),
        Standing::Rule(key) => crate::approval_rules_api::make_rule(db, key),
    }
}

/// The chat and canonical folder an "allow this folder" answer to request `val_id` would allow,
/// or the reason it cannot.
pub(crate) fn folder_to_allow(
    db: &hq_db::Database,
    val_id: &str,
) -> Result<(String, String), String> {
    use hq_agent::governance::{approval_scope, folder_scope};
    let (tool, args, key) = hq_db::owner_approvals::call_of(db, val_id)
        .map_err(|_| "the request could not be read".to_string())?
        .ok_or_else(|| "that request is not an approval".to_string())?;
    let scope =
        approval_scope(&key).ok_or_else(|| "that request does not belong to a chat".to_string())?;
    let folder = folder_scope::candidate_folder(&tool, &args, None)
        .ok_or_else(|| "this call does not name a folder that can be allowed".to_string())?;
    Ok((scope.to_string(), folder.to_string_lossy().into_owned()))
}

/// The offer to allow typing in one terminal, for a card about a line that an allow could cover.
/// `taint` is what the chat had read when it asked: with somebody else's text in it the allow would
/// be paused, so the card does not offer one that would seem not to work.
pub(crate) fn typing_offer(
    tool: &str,
    args: &serde_json::Value,
    taint: Option<Option<&str>>,
) -> Option<serde_json::Value> {
    use hq_tools::host_terminal::{KIND, TOOL, allow_place};
    let paused = taint
        .is_some_and(|source| !source.is_some_and(hq_agent::governance::is_own_computer_source));
    (tool == TOOL && !paused && allow_place(args).is_some())
        .then(|| serde_json::json!({ "label": KIND, "runs_code": false, "cloud": false }))
}

/// The chat, computer, folder and kind an "allow this kind here" answer to request `val_id` would
/// allow, read from the call itself, or the reason it cannot be allowed (only a workspace command, a listed cloud command or typing in a terminal can).
fn pattern_to_allow(
    db: &hq_db::Database,
    val_id: &str,
) -> Result<(String, String, String, String), String> {
    use hq_agent::governance::approval_scope;
    let (tool, args, key) = hq_db::owner_approvals::call_of(db, val_id)
        .map_err(|_| "the request could not be read".to_string())?
        .ok_or_else(|| "that request is not an approval".to_string())?;
    let scope =
        approval_scope(&key).ok_or_else(|| "that request does not belong to a chat".to_string())?;
    if tool == hq_tools::host_terminal::TOOL {
        let (host, terminal) = hq_tools::host_terminal::allow_place(&args)
            .ok_or_else(|| "a line like this asks every time".to_string())?;
        return Ok((
            scope.to_string(),
            host,
            terminal,
            hq_tools::host_terminal::KIND.into(),
        ));
    }
    let kind = (tool == hq_tools::host_run::TOOL)
        .then(|| hq_tools::host_run::grantable_kind(&args))
        .flatten()
        .ok_or_else(|| "this command is not one that can be allowed for a chat".to_string())?;
    let text = |k: &str| {
        args.get(k)
            .and_then(|v| v.as_str())
            .map(|v| v.trim().to_string())
    };
    let (host, cwd) = text("host")
        .zip(text("cwd"))
        .ok_or_else(|| "this command names no computer and folder".to_string())?;
    Ok((scope.to_string(), host, cwd, kind.label))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn asked(db: &hq_db::Database, text: &str) -> (String, serde_json::Value) {
        let args = json!({ "action": "type", "host": "laptop", "terminal": "phone", "text": text });
        let id = format!("item-{text}");
        let item = hq_core::types::ValueItem::new(
            hq_db::owner_approvals::SOURCE,
            hq_core::types::ValueKind::ActionNeeded,
            "t",
            "b",
        )
        .with_dedup_key(format!("owner-approval:web:t1:host_terminal:{id}"));
        hq_db::value_items::insert(db, &item).unwrap();
        hq_db::owner_approvals::record(db, &item.id, hq_tools::host_terminal::TOOL, &args).unwrap();
        (item.id, args)
    }

    #[test]
    fn a_line_in_a_terminal_can_be_allowed_unless_it_asks_every_time() {
        let db = hq_db::Database::open_memory().unwrap();
        let (id, args) = asked(&db, "adb devices");
        assert_eq!(
            typing_offer("host_terminal", &args, None).unwrap()["label"],
            "typing"
        );
        let standing = wanted(&db, &id, ALLOW_PATTERN_ACTION).unwrap().unwrap();
        grant(&db, &standing).unwrap();
        assert!(
            hq_db::owner_command_grants::allows(&db, "web:t1", "laptop", "phone", "typing")
                .unwrap()
        );
        let (id, args) = asked(&db, "rm -rf build");
        assert!(typing_offer("host_terminal", &args, None).is_none());
        assert!(wanted(&db, &id, ALLOW_PATTERN_ACTION).is_err());
    }

    #[test]
    fn no_allow_is_offered_where_it_would_be_paused() {
        let args = json!({ "action": "type", "host": "laptop", "text": "adb devices" });
        let offered = |taint| typing_offer("host_terminal", &args, taint).is_some();
        assert!(offered(Some(Some("host_terminal"))));
        assert!(!offered(Some(Some("web_fetch"))));
        assert!(!offered(Some(None)), "a source nobody recorded");
    }
}
