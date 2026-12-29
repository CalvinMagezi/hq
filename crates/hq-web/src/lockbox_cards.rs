//! The cards a level settles. A level the owner sets in Settings, Lockbox answers what a card was still
//! asking, and Off also rules out every call that caller has waiting with that tool. Those cards are
//! taken back, so nothing is left in Needs you that would do nothing when pressed.
//!
//! Taking a card back is not an answer and spends no approval, and the level itself is what stops a
//! call (`hq_tools::lockbox::door`), so a card this misses still lets nothing through.

use hq_db::{Database, card_withdraw};
use hq_lockbox::{Access, Who};
use hq_tools::lockbox::door::levels;
use hq_tools_web::remote_mcp;

/// After the owner set `access` for `who` on `item`. `every`: they set it for everything at once.
pub(crate) fn settle(db: &Database, who: &Who, item: &str, access: Access, every: bool) {
    if let Err(e) = try_settle(db, who, item, access, every) {
        tracing::warn!(error = %e, "lockbox: cards a level settles stay waiting");
    }
}

fn try_settle(
    db: &Database,
    who: &Who,
    item: &str,
    access: Access,
    every: bool,
) -> anyhow::Result<()> {
    levels::withdraw_asked(db, who, item)?;
    if !access.is_off() {
        return Ok(());
    }
    let Some(connection) = levels::connection_of(db, who)? else {
        return Ok(());
    };
    let mut tools = remote_mcp::tools_of(item);
    // A card for one of these does not say which item it is for, so only shutting out of all takes it.
    if every {
        tools.extend(
            [
                hq_tools::google::TOOL,
                hq_tools::github_user::api_tool::TOOL,
                hq_tools::lockbox::CALL_TOOL,
            ]
            .map(String::from),
        );
    }
    for tool in tools {
        let prefixes = [crate::oauth::guard::approval_prefix(&connection, &tool)];
        for card in card_withdraw::open(db, &prefixes)? {
            card_withdraw::withdraw(db, &prefixes, &card.id, levels::ANSWERED)?;
        }
    }
    Ok(())
}
