//! HQ closes its own cards once it no longer needs them, so nothing is left for the owner to
//! dismiss by hand.
//!
//! Two ways. A call that goes ahead without the card's yes (a rule, a folder allow, a charter,
//! walking away) closes the waiting card for exactly that call here, with no model involved. And
//! the model is told each turn what still waits, and withdraws it with `ask_owner` when the
//! owner's words or its own work have answered it.
//!
//! Closing never approves: it is the opposite of an answer, and nothing runs because of it
//! (`hq_db::card_withdraw`).

use anyhow::Result;
use hq_db::card_withdraw::{self, OpenCard};
use serde_json::{Value, json};

use super::ask_owner::ASK_OWNER_TOOL;
use super::governed_tool::GovernedTool;
use super::owner_approval::OwnerApproval;

/// Most cards named in the turn's note, the newest ones.
const NOTE_CARDS: usize = 8;
const TITLE_CHARS: usize = 80;
/// Why Activity says a card left when the call it asked about went ahead anyway.
const WENT_AHEAD: &str = "it went ahead without needing your yes";

impl OwnerApproval {
    /// Every card from the owner's chats that still waits.
    fn open_cards(&self) -> Result<Vec<OpenCard>> {
        card_withdraw::open(&self.db, &self.cap_prefixes()?)
    }

    /// The call is about to run, so a card still asking for exactly it has nothing left to ask.
    pub(super) fn close_ran(&self, tool: &str, args: &Value) {
        let cards = match self.open_cards() {
            Ok(cards) => cards,
            Err(e) => {
                tracing::warn!(%e, "owner approval: reading the open cards failed");
                return;
            }
        };
        if !cards.iter().any(|c| c.tool == tool) {
            return;
        }
        let Ok(stored) = self.stored_text(tool, args) else {
            return;
        };
        let key = self.key(tool, args, stored.as_deref());
        // The same call, whichever of the owner's chats asked.
        let same = key.strip_prefix(&self.prefix()).unwrap_or(&key);
        for card in cards {
            if card.dedup_key.ends_with(&format!(":{same}"))
                && let Err(e) = card_withdraw::withdraw_key(&self.db, &card.dedup_key, WENT_AHEAD)
            {
                tracing::warn!(%e, "owner approval: closing an unneeded card failed");
            }
        }
    }

    /// What the model reads at the start of a turn when something still waits; `None` otherwise.
    pub(crate) fn open_cards_note(&self) -> Option<String> {
        let cards = self.open_cards().ok()?;
        if cards.is_empty() {
            return None;
        }
        let lines: Vec<String> = cards
            .iter()
            .skip(cards.len().saturating_sub(NOTE_CARDS))
            .map(|c| {
                let title = card_withdraw::plain_line(&c.title, TITLE_CHARS);
                if c.tool == ASK_OWNER_TOOL {
                    format!("- {}: your question \"{title}\"", c.id)
                } else {
                    format!("- {}: a yes for {}, \"{title}\"", c.id, c.tool)
                }
            })
            .collect();
        Some(format!(
            "Cards of yours still waiting on the owner:\n{}\nIf their words or your own work have \
             answered one, or the job no longer needs it, close it with {ASK_OWNER_TOOL} \
             action=withdraw, card_id and why (load it with tool_search), and say so in a few \
             words. Typed words are not a yes: a call that still needs one keeps its card.",
            lines.join("\n")
        ))
    }

    /// The `open` action of `ask_owner`.
    pub(super) fn list_cards(&self) -> Result<Value, String> {
        let cards = self.open_cards().map_err(|_| unreadable())?;
        let cards: Vec<Value> = cards
            .iter()
            .map(|c| {
                json!({
                    "card_id": c.id,
                    "kind": if c.tool == ASK_OWNER_TOOL { "question" } else { "approval" },
                    "tool": c.tool,
                    "title": card_withdraw::plain_line(&c.title, TITLE_CHARS),
                })
            })
            .collect();
        Ok(json!({ "cards": cards }))
    }

    /// The `withdraw` action of `ask_owner`, by card id or by the id of a question.
    pub(super) fn withdraw_card(&self, args: &Value) -> Result<Value, String> {
        let text = |key: &str| {
            args.get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        };
        let why = text("why").ok_or("give `why`: one line the owner will read on why it closed")?;
        let id = match (text("card_id"), text("ask_id")) {
            (Some(card), _) => card.trim_start_matches("val_").to_string(),
            (None, Some(ask)) => hq_db::owner_asks::get(&self.db, ask)
                .map_err(|_| unreadable())?
                .and_then(|a| a.item_id)
                .unwrap_or_default(),
            (None, None) => return Err("give the `card_id` from action open, or `ask_id`".into()),
        };
        let prefixes = self.cap_prefixes().map_err(|_| unreadable())?;
        match card_withdraw::withdraw(&self.db, &prefixes, &id, why).map_err(|_| unreadable())? {
            Some(card) => Ok(json!({
                "status": "withdrawn",
                "card_id": card.id,
                "title": card_withdraw::plain_line(&card.title, TITLE_CHARS),
                "next": "It left their lists. It was not approved, so nothing runs because of it. Say in your reply, in a few words, that you closed it and why.",
            })),
            None => Ok(json!({
                "status": "not_waiting",
                "next": "No card of yours waits under that id: it was answered, dismissed or lapsed. Action open lists what still waits.",
            })),
        }
    }
}

impl GovernedTool {
    /// Called where every allowed call ends up (`run_tracked`), whatever let it through.
    pub(super) fn close_answered_card(&self, args: &Value, narrowed: bool) {
        let approval = self
            .owner_approval
            .as_deref()
            .or_else(|| self.park_raiser.as_deref().map(|r| r.approval()));
        // A helper start narrowed for outside text is not the call a card would have run.
        if let Some(approval) = approval
            && !narrowed
        {
            approval.close_ran(self.inner.name(), args);
        }
    }
}

fn unreadable() -> String {
    "The inbox could not be read, so nothing was closed.".into()
}

#[cfg(test)]
#[path = "card_close_tests.rs"]
mod tests;
