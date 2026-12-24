//! Lending the owner's Chrome to a helper. The owner approves one card naming a helper, a list of
//! sites and a length of time. The helper then opens tabs of its own on those sites and reads and
//! presses in them, and nothing else: no other tab, no other site, no upload, payment, deletion or
//! saved login.
//!
//! The lend lives in this process, keyed by the helper's session, so a helper cannot write one and a
//! restart ends them all. The extension holds each command to the lent sites again at the moment it
//! runs, which covers a tab that navigated between the check here and the command there.

use super::*;
use std::collections::HashMap;

/// Sites one lend may name.
pub(super) const MAX_ORIGINS: usize = 10;
/// Tabs one helper may have open.
const MAX_TABS: usize = 12;
/// What a helper may ask for, by the name in `do`.
const OPS: [&str; 11] = [
    "tabs",
    "open",
    "close",
    "look",
    "changes",
    "act",
    "act_batch",
    "wait",
    "screenshot",
    "console_errors",
    "network_errors",
];

#[derive(Debug, Clone)]
struct Lend {
    /// The owner chat that made it: its revoke ends it.
    by: String,
    profile: String,
    origins: Vec<String>,
    until: Instant,
    tabs: Vec<i64>,
    id: u64,
}

#[derive(Default)]
struct Book {
    held: HashMap<String, Lend>,
    next: u64,
}

static LENT: LazyLock<Mutex<Book>> = LazyLock::new(Mutex::default);

fn book() -> std::sync::MutexGuard<'static, Book> {
    LENT.lock().expect("lend lock poisoned")
}

/// Ends the lends `owner` made.
pub(super) fn end_by(owner: &str) {
    book().held.retain(|_, l| l.by != owner);
}

/// Ends every lend.
pub(super) fn end_all() {
    book().held.clear();
}

/// Whether the lend `(helper, id)` is still the live one.
pub(super) fn still((helper, id): &(String, u64)) -> bool {
    book()
        .held
        .get(helper)
        .is_some_and(|l| l.id == *id && Instant::now() < l.until)
}

fn live(helper: &str) -> Result<Lend, Fail> {
    book()
        .held
        .get(helper)
        .filter(|l| Instant::now() < l.until)
        .cloned()
        .ok_or_else(|| {
            fail(
                "not_lent",
                "The owner has not lent you a browser, or the time ran out. Ask the HQ chat that started you to lend one, naming the sites.",
            )
        })
}

fn keep_tab(helper: &str, id: u64, tab: i64) {
    if let Some(l) = book().held.get_mut(helper).filter(|l| l.id == id)
        && !l.tabs.contains(&tab)
    {
        l.tabs.push(tab);
    }
}

fn drop_tab(helper: &str, tab: i64) {
    if let Some(l) = book().held.get_mut(helper) {
        l.tabs.retain(|t| *t != tab);
    }
}

fn helper_name(params: &Value) -> Result<String, Fail> {
    params["helper"]
        .as_str()
        .filter(|h| {
            !h.is_empty()
                && h.len() <= 80
                && h.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        })
        .map(str::to_string)
        .ok_or_else(|| fail("invalid_params", "`helper` is the helper's session id"))
}

fn lent_origins(params: &Value) -> Result<Vec<String>, Fail> {
    let list = params["origins"].as_array().map_or(&[][..], Vec::as_slice);
    let origins: Vec<String> = list
        .iter()
        .filter_map(Value::as_str)
        .filter(|o| browser_policy::origin_of(o).as_deref() == Some(*o))
        .map(str::to_string)
        .collect();
    if origins.is_empty() || origins.len() != list.len() || origins.len() > MAX_ORIGINS {
        return Err(fail(
            "invalid_params",
            "`origins` is one to ten sites, such as https://example.com",
        ));
    }
    Ok(origins)
}

/// `browser.lend`: the owner's card becomes a lend.
pub(super) fn lend(server: &ProbeServer, params: &Value) -> Result<Value, Fail> {
    if browser_policy::classify("lend", params) == Tier::Blocked {
        return Err(fail("blocked", browser_policy::HARD_BLOCK_MESSAGE));
    }
    let owner = browser_approval::verified_session("browser.lend", params).map_err(session_fail)?;
    // Read before the card is spent: a stop from here on beats this lend.
    let seen = GRANT.revokes(&owner);
    let profile = profile_of(server, params)?;
    let helper = helper_name(params)?;
    let origins = lent_origins(params)?;
    browser_approval::consume("browser.lend", params).map_err(approval_fail)?;
    let secs = browser_policy::grant_minutes(params) * 60;
    let mut held = book();
    if GRANT.revokes(&owner) != seen {
        return Err(fail(
            "grant_revoked",
            "A revoke came in while the browser was being lent, so it was not. Ask again.",
        ));
    }
    held.next += 1;
    let id = held.next;
    // Lending again to the same helper keeps the tabs it already opened in that profile.
    let tabs = held
        .held
        .get(&helper)
        .filter(|l| l.profile == profile)
        .map(|l| l.tabs.clone())
        .unwrap_or_default();
    held.held.insert(
        helper.clone(),
        Lend {
            by: owner,
            profile,
            origins: origins.clone(),
            until: Instant::now() + Duration::from_secs(secs),
            tabs,
            id,
        },
    );
    Ok(json!({ "lent_to": helper, "origins": origins, "lent_for_secs": secs }))
}

/// The helper's tabs as the extension lists them now, each with its origin.
fn own_tabs(server: &ProbeServer, lend: &Lend) -> Result<Vec<Value>, Fail> {
    let reply = server
        .send_command(Some(&lend.profile), "tabs", &json!({}), COMMAND_TIMEOUT)
        .map_err(|e| bridge_fail(&e))?;
    let all = unwrap_reply(&reply)?;
    Ok(all["tabs"]
        .as_array()
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .filter(|t| t["id"].as_i64().is_some_and(|id| lend.tabs.contains(&id)))
        .cloned()
        .collect())
}

fn on_lent_site(lend: &Lend, url: &str) -> Option<String> {
    browser_policy::origin_of(url).filter(|o| lend.origins.contains(o))
}

/// The tab a call names, when it is the helper's own.
fn own_tab(lend: &Lend, params: &Value) -> Result<i64, Fail> {
    let tab = tab_id(params)?;
    lend.tabs.contains(&tab).then_some(tab).ok_or_else(|| {
        fail(
            "not_your_tab",
            "That tab is not one you opened. `open` one on a site you were lent, or list `tabs`.",
        )
    })
}

fn send(
    server: &ProbeServer,
    lend: &Lend,
    helper: &str,
    op: &str,
    mut sent: Value,
) -> Result<Value, Fail> {
    sent["allowed_origins"] = json!(lend.origins);
    // `changes` compares with this helper's own last read, not another agent's.
    sent["reader"] = json!(helper);
    let reply = server
        .send_command(Some(&lend.profile), op, &sent, timeout_for(op))
        .map_err(|e| bridge_fail(&e))?;
    unwrap_reply(&reply)
}

/// `browser.helper`: one call from a helper, under its lend.
pub(super) fn call(server: &ProbeServer, params: &Value) -> Result<Value, Fail> {
    if browser_policy::hard_block(params).is_some() {
        return Err(fail("blocked", browser_policy::HARD_BLOCK_MESSAGE));
    }
    let helper = browser_approval::spend_call("browser.helper", params).map_err(session_fail)?;
    let lend = live(&helper)?;
    let op = params["do"].as_str().unwrap_or("");
    let Some(op) = OPS.into_iter().find(|o| *o == op) else {
        return Err(fail("invalid_params", "a helper has no such browser step"));
    };
    match op {
        "tabs" => {
            let mut tabs = own_tabs(server, &lend)?;
            // A tab of the helper's that wandered off its sites is listed with nothing of the
            // page it is on now.
            for tab in &mut tabs {
                if on_lent_site(&lend, tab["url"].as_str().unwrap_or("")).is_none() {
                    tab["url"] = json!("");
                    tab["title"] = json!("");
                }
            }
            Ok(json!({ "tabs": tabs, "origins": lend.origins }))
        }
        "open" => {
            let sent = extension_params("open", params)?;
            if on_lent_site(&lend, sent["url"].as_str().unwrap_or("")).is_none() {
                return Err(fail(
                    "not_lent",
                    format!("You were lent only: {}.", lend.origins.join(", ")),
                ));
            }
            if own_tabs(server, &lend)?.len() >= MAX_TABS {
                return Err(fail("too_many_tabs", "Close a tab before opening another."));
            }
            let mut sent = sent;
            sent["group"] = json!(format!("HQ {helper}"));
            let out = send(server, &lend, &helper, "open", sent)?;
            if let Some(tab) = out["tab_id"].as_i64() {
                keep_tab(&helper, lend.id, tab);
            }
            Ok(out)
        }
        "act" | "act_batch" => act(server, &helper, &lend, op, params),
        _ => {
            let tab = own_tab(&lend, params)?;
            let out = send(server, &lend, &helper, op, extension_params(op, params)?)?;
            if op == "close" {
                drop_tab(&helper, tab);
            }
            if let Some(popup) = out["new_tab_id"].as_i64() {
                keep_tab(&helper, lend.id, popup);
            }
            Ok(out)
        }
    }
}

fn act(
    server: &ProbeServer,
    helper: &str,
    lend: &Lend,
    op: &str,
    params: &Value,
) -> Result<Value, Fail> {
    if browser_policy::classify(op, params) == Tier::OwnerAsk {
        return Err(fail(
            "not_for_helpers",
            "A helper cannot upload, use a saved login, or take a step marked sensitive. Report it and let the owner do it.",
        ));
    }
    let sent = extension_params(op, params)?;
    let steps: Vec<Value> = match sent.get("steps").and_then(Value::as_array) {
        Some(list) => list.clone(),
        None => vec![sent["step"].clone()],
    };
    // A step with no element would land wherever the page's focus is, which may be an embedded
    // frame from a site that was not lent.
    let needs_ref = |s: &Value| {
        let kind = s["kind"].as_str().unwrap_or("");
        kind != "scroll" && !browser_policy::TAB_STEPS.contains(&kind)
    };
    if steps.iter().any(|s| needs_ref(s) && !s["ref"].is_string()) {
        return Err(fail(
            "invalid_params",
            "each step needs the `ref` from `look`",
        ));
    }
    let tab = own_tab(lend, params)?;
    let origin = own_tabs(server, lend)?
        .iter()
        .find(|t| t["id"].as_i64() == Some(tab))
        .and_then(|t| on_lent_site(lend, t["url"].as_str().unwrap_or("")))
        .ok_or_else(|| fail("not_lent", "That tab is not on a site you were lent."))?;
    let under = Under {
        ticket: None,
        since: None,
        store: None,
        lent: Some((helper.to_string(), lend.id, lend.origins.clone())),
    };
    let out = run_steps(server, &steps, &lend.profile, &under, (tab, origin))?;
    for popup in out["diff"]["popups"].as_array().into_iter().flatten() {
        if let Some(id) = popup["tab_id"].as_i64() {
            keep_tab(helper, lend.id, id);
        }
    }
    Ok(out)
}
