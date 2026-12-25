//! Website logins out of HQ's Lockbox, typed in the owner's Chrome on whichever computer it runs.
//!
//! The model names a login; this file opens it once the owner said yes and hands it to that computer's
//! host with the one call, which types it and keeps nothing (`hq-host/src/browser/fill.rs`).
//!
//! The first use of a login shows a card. The yes covers that login for [`OPEN_FOR`]: a sign-in is the
//! owner's own account at a site they chose, so the same question twice in a day protects nothing. It
//! lives in memory, so a restart ends it, and Stop everything does. A step marked `sensitive` beside a
//! login (a password that confirms a payment or a deletion) always has a card of its own.

use std::collections::{BTreeSet, HashMap};
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use anyhow::Result;
use serde_json::{Map, Value};

use crate::agent_host::Host;
use crate::lockbox::logins;

use super::host_error;
use super::sign_in::{steps, types_a_login};

pub(super) const OPEN_FOR: Duration = Duration::from_secs(8 * 60 * 60);

static OPEN: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(Mutex::default);

fn open_now() -> MutexGuard<'static, HashMap<String, Instant>> {
    let mut open = OPEN.lock().unwrap_or_else(|e| e.into_inner());
    open.retain(|_, until| Instant::now() < *until);
    open
}

/// The logins a call types, by name.
fn named(args: &Value) -> BTreeSet<String> {
    steps(args)
        .iter()
        .filter(|s| s["kind"] == "fill_secret")
        .filter_map(|s| s["secret"]["name"].as_str().map(str::to_string))
        .collect()
}

/// Whether a login the call types is in the Lockbox, so it has to travel to the computer.
fn any_here(args: &Value) -> bool {
    named(args).iter().any(|n| logins::find(n).is_some())
}

/// Refuses a call whose login would travel to `host` over a link that is not safe for one. Asked
/// before the owner's card and again before the login is opened.
pub(super) fn may_travel(host: &Host, args: &Value) -> Result<()> {
    if any_here(args) {
        host.takes_logins().map_err(|e| host_error(host, &e))?;
    }
    Ok(())
}

/// Whether every login the call types is in the Lockbox.
pub(super) fn all_here(args: &Value) -> bool {
    types_a_login(args) && named(args).iter().all(|n| logins::find(n).is_some())
}

fn only_signs_in(args: &Value) -> bool {
    steps(args)
        .iter()
        .all(|s| s["sensitive"] != true && s["kind"] != "upload")
}

/// Whether one yes will do for the next times too: what the card says, and what [`opened`] keeps.
pub(super) fn one_yes_covers(args: &Value) -> bool {
    all_here(args) && only_signs_in(args)
}

/// Whether the owner has said yes to these logins already.
pub(super) fn already_open(args: &Value) -> bool {
    if !types_a_login(args) || !only_signs_in(args) {
        return false;
    }
    let open = open_now();
    named(args).iter().all(|n| open.contains_key(n))
}

/// The owner said yes to this call on a card.
pub(super) fn opened(args: &Value) {
    if one_yes_covers(args) {
        let until = Instant::now() + OPEN_FOR;
        open_now().extend(named(args).into_iter().map(|n| (n, until)));
    }
}

pub(super) fn close_all() {
    open_now().clear();
}

/// The Lockbox's logins this call types, for `host` to type on `origin`.
pub(super) fn lend(host: &Host, args: &Value, origin: &str) -> Result<Map<String, Value>> {
    may_travel(host, args)?;
    logins::lend(named(args), &[origin.to_string()])
}

#[cfg(test)]
mod tests;
