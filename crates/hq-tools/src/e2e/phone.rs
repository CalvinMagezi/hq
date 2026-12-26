//! The phone a run names: which one it is, and which browser on it is for tests. Both are looked up before
//! the owner is asked, are on the card, and are part of the yes. A start on anything else asks again.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard};

use super::*;
pub(super) use crate::lockbox::door::test_run::{Phone, card_line};

/// What the last look found for each computer and phone a call named, for the card and the key of the yes.
static SEEN: LazyLock<Mutex<HashMap<(String, String), Phone>>> = LazyLock::new(Mutex::default);

fn seen_all() -> MutexGuard<'static, HashMap<(String, String), Phone>> {
    SEEN.lock().unwrap_or_else(|e| e.into_inner())
}

/// The phone this call names, as it was when last looked for.
pub(super) fn seen(args: &Value) -> Option<Phone> {
    let key = (word(args, "host"), word(args, "phone"));
    seen_all().get(&key).cloned()
}

/// Looks for the phone this run names on `host`: `None` when it names none. The error is said to the caller.
/// A host too old to know about phones would open the browser on the computer instead.
pub(super) fn find(host: &Host, args: &Value) -> Result<Option<Phone>, String> {
    let named = word(args, "phone");
    if named.is_empty() {
        return Ok(None);
    }
    let there = host
        .lane("e2e.list", &json!({ "phones": true }))
        .map_err(|e| host_error(host, &e).to_string())?;
    let phones = there["phones"].as_array().ok_or_else(|| {
        format!(
            "{} cannot test on a phone yet: its host program needs an update (host_update).",
            host.name()
        )
    })?;
    let mut called = phones
        .iter()
        .filter(|p| p["name"] == json!(named) || p["id"] == json!(named));
    let phone = match (called.next(), called.next()) {
        (Some(phone), None) => phone,
        (None, _) => {
            return Err(format!(
                "No phone called {named:?} is plugged into {} with USB debugging allowed. `list` names the ones that are.",
                host.name()
            ));
        }
        _ => {
            return Err(format!(
                "Two phones called {named:?} are plugged into {}: use the id from `list`.",
                host.name()
            ));
        }
    };
    let (Some(id), Some(app), Some(browser)) = (
        phone["id"].as_str(),
        phone["browser"]["app"].as_str(),
        phone["browser"]["name"].as_str(),
    ) else {
        return Err(format!(
            "{named} has no browser for tests. Ask the owner to install Chrome Dev from the Play Store on it and leave it signed out: their own Chrome is never used for this."
        ));
    };
    let phone = Phone {
        id: id.to_string(),
        app: app.to_string(),
        browser: browser.to_string(),
    };
    seen_all().insert((word(args, "host"), named), phone.clone());
    Ok(Some(phone))
}

/// [`find`] again, right before the start: the phone must be the one the owner was asked about. With Skip
/// permissions on they are asked nothing.
pub(super) fn same(host: &Host, args: &Value, asked: Option<&Phone>) -> Result<Option<Phone>> {
    let now = find(host, args).map_err(anyhow::Error::msg)?;
    let nobody_asked = asked.is_none() && hq_tool_api::skip_permissions::on();
    if now.as_ref() != asked && !nobody_asked {
        bail!(
            "Another phone, or another browser for tests on it, is there now than the owner was asked about: start again to ask them."
        );
    }
    Ok(now)
}

/// Where a run is, for the card: the phone too, when it is on one.
pub(super) fn place(phone: &str, computer: &str) -> String {
    if phone.is_empty() {
        computer.to_string()
    } else {
        format!("the phone {phone}, plugged into {computer}")
    }
}

/// The phones of a computer for a model: an id only where two share a name.
pub(super) fn plain(phones: &Value) -> Vec<Value> {
    let phones = phones.as_array().map_or(&[][..], Vec::as_slice);
    phones
        .iter()
        .map(|p| {
            let mut out = json!({
                "name": p["name"],
                "test_browser": p["browser"]["name"].as_str().unwrap_or("none: the owner installs Chrome Dev"),
            });
            if phones.iter().filter(|o| o["name"] == p["name"]).count() > 1 {
                out["id"] = p["id"].clone();
            }
            out
        })
        .collect()
}
