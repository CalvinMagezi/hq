//! `approval_run`: a connection runs a call the owner approved by its request id, so a long one is
//! not typed out again with every byte matching.
//!
//! It is not a second way to run anything. The held call's own tool and arguments go back through
//! the same checks as the call sent again (`super::confirmation`): the approval is bound to their
//! digest and spent once, and the owner's levels, the computer and the stored text are looked at
//! anew. Only a request of this grant that is approved or still waits is replayed, so it can
//! never file a second card.

use super::{Call, Stop};
use crate::WsState;
use hq_db::connector_requests::{self as requests, State};
use hq_db::mcp_connector::GrantAccess;
use hq_tools::own_approvals as own;
use serde_json::{Value, json};

fn refused(text: String) -> Stop {
    Stop {
        outcome: "refused",
        is_error: true,
        text,
    }
}

/// The body to judge in place of an `approval_run` call; `None` for every other call.
pub(super) fn replayed(
    state: &WsState,
    grant: &GrantAccess,
    call: &Call,
    body: &Value,
) -> Result<Option<Value>, Stop> {
    if !call.via_hq_call || call.tool != own::RUN_TOOL {
        return Ok(None);
    }
    if call.through_read {
        return Err(refused(format!(
            "{} can change things: call it with hq_write. Nothing ran.",
            own::RUN_TOOL
        )));
    }
    let unreadable = |_| super::lookup_failed();
    let id = call.args["id"].as_str().unwrap_or_default().trim();
    let Some(request) = requests::get(&state.db, &grant.grant_id, id).map_err(unreadable)? else {
        return Err(refused(format!(
            "No request of yours has that id. {} lists them.",
            own::STATUS_TOOL
        )));
    };
    if !matches!(request.state, State::Approved | State::Waiting) {
        return Err(refused(format!(
            "Nothing ran: that request is {}. {}",
            request.state.as_str(),
            own::next_step(request.state, id)
        )));
    }
    let Some(held) = requests::held_call(&state.db, &grant.grant_id, id).map_err(unreadable)?
    else {
        return Err(refused(
            "HQ does not hold that call. Send it again with the same tool and arguments.".into(),
        ));
    };
    let mut body = body.clone();
    body["params"]["name"] = json!(hq_mcp::gateway::WRITE_TOOL);
    body["params"]["arguments"] = json!({ "tool": held.tool, "args": held.args });
    // The approval's key covers the stored text too: with a changed one the gate would find no
    // approval and ask again, which this must never do.
    if super::stored_text(state, &Call::of(&body)) != Some(held.stored) {
        return Err(refused(
            "Nothing ran: what this call works on changed since the owner was asked. Send the \
             call again to ask about it as it is now."
                .into(),
        ));
    }
    Ok(Some(body))
}
