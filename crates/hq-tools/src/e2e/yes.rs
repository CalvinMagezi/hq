//! The owner's yes to a browser test, kept for the rest of the day.
//!
//! A test is run again and again while an app is being fixed, and the same question each time protects
//! nothing. So the yes on a card covers later starts with exactly the same computer, addresses, engine
//! and logins. It lives in memory: a restart ends it, and Stop everything does. With Skip permissions on
//! nobody said yes to anything, so nothing is kept.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use super::*;

pub(super) const HOURS: u64 = 8;

/// What was approved, until when, and on which computer.
static GIVEN: LazyLock<Mutex<HashMap<String, (Instant, String)>>> = LazyLock::new(Mutex::default);

fn given() -> MutexGuard<'static, HashMap<String, (Instant, String)>> {
    let mut given = GIVEN.lock().unwrap_or_else(|e| e.into_inner());
    given.retain(|_, (until, _)| Instant::now() < *until);
    given
}

/// Everything the card named but the title. A login's own time is in it: a yes for one is not a yes
/// for the login that replaces it.
fn key(args: &Value) -> String {
    let mut reach = addresses(args);
    if let Some(others) = reach.get_mut(1..) {
        others.sort_unstable();
    }
    let mut logins: Vec<(String, i64)> = list_of(args, "profiles")
        .into_iter()
        .map(|name| {
            let made = lockbox::logins::find(&name).map_or(0, |m| m.created_at);
            (name, made)
        })
        .collect();
    logins.sort_unstable();
    json!([
        word(args, "host"),
        word(args, "phone"),
        phone::seen(args).map(|p| [p.id, p.app]),
        reach,
        engine_of(args),
        scripts_on(args),
        services_on(args),
        network_run(args),
        records(args),
        keeps(args),
        uploads::names(args),
        word(args, "play"),
        logins
    ])
    .to_string()
}

/// Whether the owner said yes to this start already.
pub(super) fn covers(args: &Value) -> bool {
    given().contains_key(&key(args))
}

/// [`covers`], and on this computer: a call may leave the computer out.
pub(super) fn covers_on(args: &Value, computer: &str) -> bool {
    given()
        .get(&key(args))
        .is_some_and(|(_, on)| on == computer)
}

/// The owner said yes to this start on a card.
pub(super) fn remember(args: &Value, computer: &str) {
    if !hq_tool_api::skip_permissions::on() {
        let until = Instant::now() + Duration::from_secs(HOURS * 60 * 60);
        given().insert(key(args), (until, computer.to_string()));
    }
}

pub(super) fn forget_all() {
    given().clear();
}
