//! An automated turn (a watch, a routine, a driver or follow-up turn) cannot ask the owner and wait:
//! nobody is in the chat. What it needs the owner for used to end in "ask me again from your chat",
//! which is a dead end for an owner who is only on a phone. This puts that one call on a card with
//! no model turn behind it and parks it, so the owner's yes resumes the chat and the call runs once
//! (`OwnerApproval::raise_parked`, the same path a green pull request uses).
//!
//! It is bounded: a handful of cards per turn, one card per exact call, and only for a chat the
//! owner can resume. A turn that read outside text may still raise one, because the card shows the
//! whole call and the owner decides; the parked call remembers that the chat was tainted.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::Value;

use super::owner_approval::{OwnerApproval, Raised};

/// Most cards one automated turn may raise. A model steered by outside text could otherwise fill
/// the owner's inbox.
const MAX_PER_TURN: usize = 3;

pub struct ParkRaiser {
    approval: Arc<OwnerApproval>,
    raised: AtomicUsize,
}

impl ParkRaiser {
    pub fn new(approval: Arc<OwnerApproval>) -> Arc<Self> {
        Arc::new(Self {
            approval,
            raised: AtomicUsize::new(0),
        })
    }

    /// What the chat's charter covers of this call, for a turn nobody is in (`charter_cover.rs`).
    pub(super) fn charter_cover(
        &self,
        tool: &str,
        args: &Value,
        tainted: bool,
    ) -> Option<super::charter_cover::CharterCover> {
        self.approval.charter_cover(tool, args, tainted)
    }

    /// Puts `tool` with `args` on a card for the owner and says what the model is told instead of
    /// running it. `None` when no card could be raised (the chat cannot be resumed, the turn's cards
    /// are used up, the request is too large to review): the caller then gives its old refusal.
    pub fn raise(&self, tool: &str, args: &Value, tainted: bool) -> Option<String> {
        if self.raised.load(Ordering::Relaxed) >= MAX_PER_TURN {
            return None;
        }
        let raised = self.approval.raise_parked_as(tool, args, tainted).ok()?;
        if raised == Raised::Asked {
            self.raised.fetch_add(1, Ordering::Relaxed);
        }
        Some(match raised {
            Raised::Asked | Raised::Waiting => format!(
                "Not run yet: '{tool}' needs the owner, and nobody is here, so HQ put exactly this call on a card in \
                 their inbox. Nothing ran. Carry on with whatever does not depend on it. When they approve, \
                 HQ continues this chat and you will be asked to make the call again; if they decline, say \
                 what did not run."
            ),
            Raised::Answered => format!(
                "Not run: the owner already answered this exact '{tool}' call. If they approved it, make \
                 the call again in the chat they are in; if they declined, do not look for another way."
            ),
        })
    }
}
