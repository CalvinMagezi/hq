//! Several agents on one run. The computer's host keeps who is on a lane and who has the wheel
//! (`hq-host/src/e2e_lanes/share.rs`); here are the words for it, and the owner's yes an agent needs
//! before it gets into a run somebody else started. It is the same yes it would need to start that
//! run itself, so sharing never gets an agent to a login or an address the owner did not give it.

use super::*;
use lockbox::door::test_run;

/// What both tools take. `join` is `test_browser`'s alone.
pub(super) const ACTIONS: [&str; 4] = ["share", "pass", "leave", "who"];
const ROLES: [&str; 3] = ["watch", "drive", "take_over"];
/// The longest name an agent sits under.
const MAX_NAME: usize = 100;

pub(super) fn handles(action: &str) -> bool {
    action == "join" || ACTIONS.contains(&action)
}

/// What is wrong with one of these calls, or `None`.
pub(super) fn mistake(args: &Value, action: &str) -> Option<String> {
    let name = |key: &str| {
        let v = word(args, key);
        (v.chars().count() > MAX_NAME || v.chars().any(char::is_control))
            .then(|| format!("{key} is a name as `who` shows it"))
    };
    match action {
        "share" => {
            let role = word(args, "role");
            (!role.is_empty() && !ROLES.contains(&role.as_str()))
                .then(|| format!("role is one of {}", ROLES.join(", ")))
        }
        "join" => (!plain(&word(args, "invite"), &[]))
            .then(|| "join needs `invite`: the code `share` gave whoever started the run".into()),
        "pass" => name("to"),
        "leave" => name("who"),
        _ => None,
    }
}

fn too_old(computer: &str) -> String {
    format!(
        "{computer}'s host program cannot share a run yet: update it with host_update, then start the run again."
    )
}

/// What a host from before seats answers to an op it does not know.
fn from_before_seats(e: &anyhow::Error) -> bool {
    format!("{e:#}").contains("a lane takes")
}

/// One seat call. `Err` when the computer cannot do it; `Ok` holds its reply.
fn send(ask: Ask, computer: &str, lane: &str, request: Value) -> Result<Value> {
    match ask("e2e.call", json!({ "lane": lane, "request": request })) {
        Err(e) if from_before_seats(&e) => bail!(too_old(computer)),
        reply => reply,
    }
}

/// `share`, `pass`, `leave` and `who`, for somebody already on the run.
pub(super) fn call(ask: Ask, computer: &str, action: &str, args: &Value) -> Result<Value> {
    let lane = word(args, "lane");
    let request = match action {
        "share" => json!({ "op": "share", "role": word(args, "role") }),
        "pass" => json!({ "op": "pass", "to": word(args, "to") }),
        "leave" => json!({ "op": "leave", "who": word(args, "who") }),
        _ => json!({ "op": "who" }),
    };
    let reply = send(ask, computer, &lane, request)?;
    if reply["ok"] != json!(true) {
        return Ok(json!({ "ok": false, "error": reply["error"] }));
    }
    let mut out = json!({ "ok": true, "result": reply["result"] });
    if action == "share" {
        out["next"] = json!(format!(
            "Give the other agent these: test_browser, action join, host `{computer}`, lane `{lane}`, invite `{}`. The owner approves them on a card. The invite works once, for {} minutes.",
            reply["result"]["invite"].as_str().unwrap_or("?"),
            reply["result"]["minutes"],
        ));
    }
    Ok(out)
}

/// Stops a call that would end or judge a walk that is not this caller's to end, before anything is
/// judged: the host would refuse the step after the walk had already been closed.
pub(super) fn may_end(ask: Ask, action: &str, lane: &str) -> Result<()> {
    // HQ's chat has no seat on others' runs and may end any, so no answer means carry on.
    let Ok(reply) = ask(
        "e2e.call",
        json!({ "lane": lane, "request": { "op": "who" } }),
    ) else {
        return Ok(());
    };
    let not = |key: &str| reply["result"][key] == json!(false);
    if action == "finish" && not("you_own_it") {
        bail!("only whoever started this run can finish it: `leave` it instead");
    }
    if action == "replay" && not("you_have_the_wheel") {
        bail!("a replay presses the page: ask for the wheel first");
    }
    Ok(())
}

/// [`may_end`] for a tester who is not HQ's chat: no answer means no. The one thing they may still
/// close on a run that no longer answers them is a walk of their own.
pub(super) fn must_hold(ask: Ask, action: &str, lane: &str, own_walk: bool) -> Result<()> {
    let reply = ask(
        "e2e.call",
        json!({ "lane": lane, "request": { "op": "who" } }),
    );
    let reply = match reply {
        Ok(reply) => reply,
        Err(_) if action == "finish" && own_walk => return Ok(()),
        // A host from before seats knows no `who`, and lists for a tester only what they started.
        Err(e) if from_before_seats(&e) && listed(ask, lane)? => return Ok(()),
        Err(gone) => return Err(gone),
    };
    let not = |key: &str| reply["result"][key] == json!(false);
    if action == "finish" && !own_walk && not("you_own_it") {
        bail!("only whoever started this run can finish it: `leave` it instead");
    }
    if action == "replay" && not("you_have_the_wheel") {
        bail!("a replay presses the page: ask for the wheel first");
    }
    Ok(())
}

fn listed(ask: Ask, lane: &str) -> Result<bool> {
    let runs = ask("e2e.list", json!({}))?;
    Ok(runs["lanes"]
        .as_array()
        .is_some_and(|all| all.iter().any(|l| l["id"] == json!(lane))))
}

/// What a host says of an invite, as the owner's card is built from it.
fn run_of(facts: &Value, computer: &str, lane: &str) -> Result<test_run::Run> {
    let run = &facts["run"];
    let mut logins = Vec::new();
    for name in list_of(run, "profiles") {
        logins.push(lockbox::logins::find(&name).with_context(|| {
            format!("this run signs in with {name:?}, which is not in the Lockbox")
        })?);
    }
    let addresses = list_of(run, "addresses");
    if addresses.is_empty() {
        bail!(too_old(computer));
    }
    let role = ROLES
        .into_iter()
        .find(|r| facts["role"] == json!(r))
        .unwrap_or("take_over");
    Ok(test_run::Run {
        computer: crate::helper_setup::place_of(computer).to_string(),
        phone: None,
        addresses,
        services: run["services"] == json!(true),
        network: run["network"] == json!(true),
        ours: run["engine"] == json!("ekyuma"),
        logins,
        uploads: list_of(run, "uploads"),
        join: Some(test_run::Joining {
            lane: lane.to_string(),
            owner: facts["owner"]
                .as_str()
                .unwrap_or("another agent")
                .to_string(),
            role,
        }),
    })
}

/// `join`: the host says what the run may reach, the owner says whether this agent may, and only
/// then is it seated.
pub(super) async fn join(
    tool: &TestBrowserTool,
    host: Host,
    args: &Value,
    who: hq_lockbox::Who,
    holder: String,
    session: Option<String>,
) -> Result<Value> {
    let (lane, invite) = (word(args, "lane"), word(args, "invite"));
    let asked = {
        let (host, lane, holder) = (host.clone(), lane.clone(), holder.clone());
        let request = json!({ "op": "invite", "invite": invite });
        blocking(move || {
            let ask = |method: &str, mut params: Value| {
                params["holder"] = json!(holder);
                host.lane(method, &params)
                    .map_err(|e| host_error(&host, &e))
            };
            send(&ask, host.name(), &lane, request)
        })
        .await??
    };
    if asked["ok"] != json!(true) {
        return Ok(json!({ "ok": false, "error": asked["error"] }));
    }
    if asked["result"]["already"] == json!(true) {
        bail!("you are already on this run");
    }
    let run = run_of(&asked["result"], host.name(), &lane)?;
    let target = run.addresses.first().cloned().unwrap_or_default();
    tool.yes(&who, &run, session.as_deref(), &target).await?;
    let request = json!({ "op": "join", "invite": invite, "name": who.to_string() });
    blocking(move || {
        let ask = |method: &str, mut params: Value| {
            params["holder"] = json!(holder);
            host.lane(method, &params)
                .map_err(|e| host_error(&host, &e))
        };
        let reply = send(&ask, host.name(), &lane, request)?;
        if reply["ok"] != json!(true) {
            return Ok(json!({ "ok": false, "error": reply["error"] }));
        }
        let next = if reply["result"]["you_have_the_wheel"] == json!(true) {
            "You are on the run and have the wheel: look, then act."
        } else {
            "You are on the run, watching: look, screenshot and problems work. To act, ask for the wheel."
        };
        Ok(json!({ "ok": true, "lane": lane, "result": reply["result"], "next": next }))
    })
    .await?
}

#[cfg(test)]
mod tests;
