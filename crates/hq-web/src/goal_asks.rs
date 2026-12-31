//! What an answer to a goal's card does (`hq_tools::goals::answers`). The key says which goal and
//! which question; the words and scope come from the stored goal, never from the answer.

use hq_core::ask::Answers;
use hq_db::owner_asks::Ask;
use hq_tools::goals::answers::{Cx, answer};
use hq_tools::goals::checks::HqProbe;
use serde_json::Value;

use crate::WsState;

/// The extra fields for the answer's response, or `None` when the ask is not a goal's.
pub(crate) async fn after_answer(state: &WsState, ask: &Ask, answers: &Answers) -> Option<Value> {
    let cx = Cx {
        db: &state.db,
        vault: &state.vault_path,
        probe: &HqProbe,
    };
    let out = answer(&cx, ask, answers).await?;
    state.announce_change("tasks");
    // The owner just tapped: a start is confirmed in chat now, not at the next pass.
    crate::goals_runner::report(state);
    Some(out)
}
