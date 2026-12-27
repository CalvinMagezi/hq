//! Who is calling, for the claim rules: an outside agent, anyone who has to claim before they
//! change a task, or the owner. Read only from what the runtime attests.

use serde_json::Value;

/// The actor id the gateway proved for this call (`hq_db::actors`), when it came through the MCP
/// gateway on a key HQ can name. It replaces a name the caller typed: `named: "claude"` on the
/// full key is still `env:full`.
pub(crate) fn proved_actor(args: &Value) -> Option<String> {
    args.get(hq_db::actors::ACTOR_ARG)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|a| !a.is_empty())
        .map(str::to_string)
}

/// Whether the call comes from an outside agent: an agent key, a claude.ai grant, a connector
/// or the tasks-scoped key. The owner's own ways in (the chat, the web, the CLI, a paired
/// device, the full key) and HQ's own helpers are never one, and are never held back by a lease.
pub(crate) fn is_outside_agent(args: &Value) -> bool {
    if crate::harness_session::caller_session(args).is_some() {
        return false;
    }
    if crate::harness_session::connector_label(args).is_some()
        || crate::harness_session::is_tasks_scope(args)
    {
        return true;
    }
    proved_actor(args)
        .and_then(|id| hq_db::actors::kind_of(&id))
        .is_some_and(|kind| {
            matches!(
                kind,
                hq_db::actors::Kind::AgentKey | hq_db::actors::Kind::Grant
            )
        })
}

/// Whether the caller has to claim a task before working on it (`tasks.require_lease`): every
/// launched helper, every call over MCP (a key, a grant, a connector) and HQ's own chat in a turn
/// the owner did not start. Never the owner: the web and the CLI do not come this way, a paired
/// device's own screens are proved as the owner's, and so is a turn the owner typed.
/// Wider than [`is_outside_agent`], which privacy rules use and which stays as it is.
pub(crate) fn must_claim(args: &Value) -> bool {
    if crate::harness_session::caller_session(args).is_some() || is_outside_agent(args) {
        return true;
    }
    let flag = |key: &str| args.get(key).and_then(Value::as_bool) == Some(true);
    if flag(crate::provenance::NATIVE_UNPROMPTED_ARG) {
        return true;
    }
    flag(hq_db::actors::MCP_ARG)
        && proved_actor(args).and_then(|id| hq_db::actors::kind_of(&id))
            != Some(hq_db::actors::Kind::OwnerDevice)
}
