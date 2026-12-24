//! Whether a computer can take a call right now, asked before the owner is
//! (`HqTool::cannot_run_now`): the computer answers, and it is not locked down. One short question
//! (`host.status`) answers both, and nothing on the computer changes.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::agent_host::{AgentHostError, Host, blocking};

/// Longest the question may take. A computer that is on answers in well under a second, also
/// through a tunnel; the owner is waiting for a card, so a silent one is not given the minutes a
/// real call gets.
const ASK_TIMEOUT: Duration = Duration::from_secs(12);

/// How long an answer stands, so a batch of calls to one computer asks it once.
const FRESH: Duration = Duration::from_secs(5);

/// The one computer to use when the owner named none: the only one that answers. More than
/// one is the owner's call, so it errors with the names.
pub fn only_reachable_host() -> anyhow::Result<Host> {
    let mut up: Vec<Host> = crate::agent_host::all_hosts()?
        .into_iter()
        .filter(|h| h.version().is_ok())
        .collect();
    match up.len() {
        0 => anyhow::bail!(
            "No computer is connected to HQ right now, so there is nowhere to do this. It can run once one is on: `wait_for_host` with the computer's name tells the owner the moment it is back."
        ),
        1 => Ok(up.remove(0)),
        _ => anyhow::bail!(
            "More than one computer is connected ({}). Name the one to use in `host`.",
            up.iter()
                .map(|h| h.name().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// What a call needs of its computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Needs {
    /// Only that it answers: what the host does even while it is locked down.
    Answering,
    /// That it answers and is not locked down.
    Unlocked,
}

/// Why a call on the computer `named` could not run now. An empty name is the only one that
/// answers, as the tools themselves choose it.
pub(crate) async fn blocked(named: &str, needs: Needs) -> Option<String> {
    blocked_then(named, needs, |_| None).await
}

/// [`blocked`], then `more`: a tool's own question to the computer, such as whether a phone is
/// plugged in. It runs on a blocking thread with the short timeout already set.
pub(crate) async fn blocked_then(
    named: &str,
    needs: Needs,
    more: impl FnOnce(&Host) -> Option<String> + Send + 'static,
) -> Option<String> {
    let named = named.trim().to_string();
    blocking(move || {
        let found = match named.as_str() {
            "" => only_reachable_host(),
            name => crate::agent_host::host(Some(name)),
        };
        let host = match found {
            Ok(host) => host.with_command_timeout_dyn(ASK_TIMEOUT),
            Err(e) => return Some(ended(&format!("{e:#}"))),
        };
        if !answered_just_now(host.name())
            && let Some(why) = blocked_on(&host, needs)
        {
            return Some(why);
        }
        more(&host)
    })
    .await
    .ok()
    .flatten()
}

/// Why a call on `host` could not run now.
pub(crate) fn blocked_on(host: &Host, needs: Needs) -> Option<String> {
    let name = host.name();
    match host.lockdown_status() {
        Err(AgentHostError::Unreachable { .. }) => Some(format!(
            "'{name}' is not connected to HQ right now. Use another computer if one will do \
             (`host_list` shows which are on). If it must be this one, call `wait_for_host` with \
             what should start: the owner is told the moment it is back. Carry on with whatever \
             does not need it."
        )),
        // It answered, only not this question (an older build): the call itself will tell.
        Err(AgentHostError::Api { .. }) => None,
        Ok(lock) if lock.is_null() => {
            note_answer(name);
            None
        }
        Ok(_) if needs == Needs::Answering => None,
        Ok(lock) => {
            let reason = lock["reason"].as_str().unwrap_or("no reason given");
            Some(format!(
                "'{name}' is locked down ({reason}), so nothing runs there until it is unlocked \
                 on that computer with `hq host unlock`. Use another computer if one will do \
                 (`host_list` shows which are on), and tell the owner in one line that this one \
                 is locked."
            ))
        }
    }
}

/// Whether the host refused because its build does not know the method.
pub(crate) fn too_old(e: &AgentHostError) -> bool {
    matches!(e, AgentHostError::Api { code, .. } if code == "unsupported" || code == "unknown_method")
}

fn ended(text: &str) -> String {
    match text.ends_with(['.', '!', '?']) {
        true => text.to_string(),
        false => format!("{text}."),
    }
}

/// When each computer last answered with no lockdown in force.
fn answers() -> &'static Mutex<HashMap<String, Instant>> {
    static ANSWERS: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    ANSWERS.get_or_init(Mutex::default)
}

fn note_answer(name: &str) {
    answers()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(name.to_string(), Instant::now());
}

fn answered_just_now(name: &str) -> bool {
    answers()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(name)
        .is_some_and(|at| at.elapsed() < FRESH)
}

#[cfg(all(test, unix))]
mod tests;
