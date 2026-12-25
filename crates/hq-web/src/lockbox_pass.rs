//! `hq/lockbox/pass` on the MCP address: a one-hour pass that only looks, for `hq lockbox run` on
//! another of the owner's devices or in a helper's shell (`hq_tools::google::lend`). It is a method and
//! not a tool, so an MCP client never offers it to a model.

use axum::Json;
use hq_db::actors::{self, Kind};
use hq_tools::google::lend::{self, Lent};
use serde_json::{Value, json};

use crate::WsState;
use crate::mcp_http::{rpc_err, rpc_ok};
use crate::oauth::guard;

const REFUSED: i64 = -32001;
const FAILED: i64 = -32000;
/// Passes one caller may ask for in a minute. `hq lockbox run` asks again every few seconds while the
/// owner's card waits.
const MAX_PER_MINUTE: i64 = 60;

pub(crate) async fn answer(state: &WsState, id: Value, body: &Value, actor: &str) -> Json<Value> {
    // A claude.ai connection has no shell to use one in.
    if actors::kind_of(actor) == Some(Kind::Grant) {
        return rpc_err(id, REFUSED, "a connection cannot have a pass");
    }
    if !guard::pass_allowed(&state.db, actor, MAX_PER_MINUTE) {
        return rpc_err(
            id,
            FAILED,
            "too many asks in the last minute; wait a little",
        );
    }
    let account = body["params"]["account"].as_str().unwrap_or_default();
    let lockbox = match hq_lockbox::installed() {
        Ok(l) => l,
        Err(e) => return rpc_err(id, FAILED, e.to_string()),
    };
    match lend::to_caller(&state.db, &lockbox, actor, account).await {
        Ok(Lent::Pass(p)) => rpc_ok(id, json!({"token": p.token.as_str(), "seconds": p.seconds})),
        Ok(Lent::Waiting) => rpc_ok(id, json!({"waiting": true})),
        Ok(Lent::Declined) => rpc_err(id, REFUSED, "the owner declined this"),
        Err(e) => rpc_err(id, FAILED, e.to_string()),
    }
}
