//! Lanes on the phone HQ itself runs on. A phone hub has no host program, so HQ runs the lanes in its
//! own process tree: the same runner, the same card and the same Lockbox logins as on a computer, with
//! no computer switched on. Only HQ's own engine (Ekyuma) runs on a phone, since there is no Chromium
//! to start there.

use super::*;
use crate::machines::THIS_DEVICE_ID;

/// The `host` that means this phone, as `host_overview` names it.
pub(super) const HERE: &str = THIS_DEVICE_ID;

/// What the model hears when a test has nowhere to run on a phone hub.
pub(super) const HINT: &str = "Or run it on this phone, with no computer: pass `host: this-device` (HQ's own engine only; add `scripts: true` for a page built by its scripts).";

/// Whether this HQ can run lanes itself.
pub(super) fn offered() -> bool {
    crate::machines::on_phone_hub() || cfg!(test)
}

/// Whether the call names this phone.
pub(super) fn named(args: &Value) -> bool {
    word(args, "host") == HERE
}

/// What is wrong with a call that names this phone, or `None`.
pub(super) fn mistake(args: &Value, offered: bool) -> Option<String> {
    if !named(args) {
        return None;
    }
    if !offered {
        return Some(
            "this-device is for HQ running on a phone: name one of the computers, as host_overview shows them.".into(),
        );
    }
    if arg_str(args, "action") != "start" {
        return None;
    }
    let as_phone = matches!(word(args, "device").as_str(), "phone" | "weak_phone");
    (word(args, "engine") == "chromium" || as_phone || !word(args, "phone").is_empty()).then(|| {
        "This phone runs tests with HQ's own engine (ekyuma) only: leave out engine chromium, device and phone, or name a computer.".into()
    })
}

/// One `e2e.*` call to the lanes of this program.
#[cfg(unix)]
pub(super) fn lane(method: &str, params: &Value) -> std::result::Result<Value, AgentHostError> {
    hq_host::lanes_in_this_program(method, params).map_err(|(code, message)| AgentHostError::Api {
        code: code.into(),
        message,
    })
}

#[cfg(not(unix))]
pub(super) fn lane(_method: &str, _params: &Value) -> std::result::Result<Value, AgentHostError> {
    Err(AgentHostError::Api {
        code: "unsupported".into(),
        message: "browser lanes need Android, Linux or macOS".into(),
    })
}

/// Whether `lane` runs here, so a later call finds it without naming the place again.
pub(super) fn holds(id: &str) -> bool {
    !id.is_empty()
        && offered()
        && lane("e2e.list", &json!({})).is_ok_and(|r| {
            r["lanes"]
                .as_array()
                .is_some_and(|all| all.iter().any(|l| l["id"] == json!(id)))
        })
}

/// Where a run happens.
pub(super) enum Place {
    Computer(Host),
    Here,
}

impl Place {
    /// The name an approval is kept under.
    pub(super) fn name(&self) -> &str {
        match self {
            Place::Computer(host) => host.name(),
            Place::Here => HERE,
        }
    }

    /// The name in a sentence.
    pub(super) fn words(&self) -> &str {
        match self {
            Place::Computer(host) => host.name(),
            Place::Here => "this phone",
        }
    }

    pub(super) fn lane(&self, method: &str, params: &Value) -> Result<Value> {
        match self {
            Place::Computer(host) => host.lane(method, params).map_err(|e| host_error(host, &e)),
            Place::Here => lane(method, params).map_err(|e| anyhow::anyhow!(brief(&e))),
        }
    }
}

/// The lane a call is about, if it is about one. A `start` opens its own: a lane named on it by
/// mistake must not move the run away from the computer the owner's card named.
pub(super) fn lane_of(args: &Value, action: &str) -> String {
    if action == "start" {
        String::new()
    } else {
        word(args, "lane")
    }
}

/// The place a call runs: the one it names, else where its lane already is, else the only computer
/// there is. On a phone with no computer on, looking at lists and logins is answered here, and
/// starting a run says how to run it here, so that the owner's card names the phone.
pub(super) async fn place(args: &Value, action: &str) -> Result<Place> {
    let named = word(args, "host");
    if named == HERE {
        return Ok(Place::Here);
    }
    if !named.is_empty() {
        let host = blocking(move || crate::agent_host::host(Some(&named))).await??;
        return Ok(Place::Computer(host));
    }
    let id = lane_of(args, action);
    let phone = crate::machines::on_phone_hub();
    if phone && blocking(move || holds(&id)).await? {
        return Ok(Place::Here);
    }
    match blocking(crate::host_ready::only_reachable_host).await? {
        Ok(host) => Ok(Place::Computer(host)),
        Err(_) if phone && matches!(action, "list" | "logins") => Ok(Place::Here),
        Err(e) if phone => Err(anyhow::anyhow!("{e:#} {HINT}")),
        Err(e) => Err(e),
    }
}
