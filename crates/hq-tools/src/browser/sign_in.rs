//! Signing in with a saved login (`fill_secret`): what the owner's card says.
//!
//! The model names a login and a field; the value stays on the computer. Before the card is made
//! the tool checks, on that computer, that each named login exists and is saved for the site the
//! tab is on, and reads the role and name of the controls the steps touch. Those facts are pinned
//! on the arguments ([`CARD_ARG`]), so the approval covers exactly what the card showed.

use anyhow::{Result, bail};
use serde_json::{Value, json};

use super::{clip, from_lockbox, host_error};
use crate::agent_host::Host;

/// The facts `pin_target` puts on a sign-in's arguments. Whatever a model sent under this name is
/// removed first.
pub(super) const CARD_ARG: &str = "sign_in";
/// The most of a page's own words for a control that reach the card.
const MAX_CONTROL_NAME: usize = 40;
/// Stands for any password on the card, whatever its length.
const DOTS: &str = "••••••••";
pub const TAINT_NOTE: &str = "This chat has read web pages. Check the site below is the one you \
     mean; it is on this login's own list, which only you can change.";

pub(super) fn steps(args: &Value) -> Vec<&Value> {
    let mut out: Vec<&Value> = args
        .get("step")
        .filter(|s| s.is_object())
        .into_iter()
        .collect();
    if let Some(list) = args.get("steps").and_then(Value::as_array) {
        out.extend(list);
    }
    out
}

/// Whether this call types a saved login.
pub fn types_a_login(args: &Value) -> bool {
    steps(args).iter().any(|s| s["kind"] == "fill_secret")
}

/// A page's words, safe to put on a card: one line, no control or formatting characters (a
/// right-to-left override could make a name read as another), cut short.
fn page_words(text: &str) -> String {
    let plain: String = text
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| {
            !c.is_control()
                && !matches!(*c as u32, 0x200B..=0x200F | 0x2028..=0x202E | 0x2060..=0x2069 | 0xFEFF)
        })
        .filter(|c| !matches!(c, '“' | '”' | '"'))
        .collect();
    clip(
        plain
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .as_str(),
        MAX_CONTROL_NAME,
    )
}

/// `textbox “Email”`, or the ref alone when the page did not say.
fn control(described: &Value, reference: &str) -> String {
    let found = described["controls"]
        .as_array()
        .and_then(|list| list.iter().find(|c| c["ref"] == reference));
    let role = page_words(found.and_then(|c| c["role"].as_str()).unwrap_or(""));
    let name = page_words(found.and_then(|c| c["name"].as_str()).unwrap_or(""));
    match (role.is_empty(), name.is_empty()) {
        (false, false) => format!("{role} “{name}”"),
        (false, true) => format!("a {role} with no name"),
        _ => format!("control {}", page_words(reference)),
    }
}

fn step_line(step: &Value, described: &Value) -> String {
    let kind = step["kind"].as_str().unwrap_or("");
    let target = step["ref"]
        .as_str()
        .map(|r| control(described, r.trim_start_matches('[').trim_end_matches(']')));
    if kind == "fill_secret" {
        let into = target.unwrap_or_default();
        return match step["secret"]["field"].as_str() {
            Some("password") => format!("Type the password {DOTS} into {into}"),
            _ => format!("Type the username into {into}"),
        };
    }
    let mut line = match kind {
        "press" => format!("Press {}", page_words(step["key"].as_str().unwrap_or(""))),
        "fill" => format!("Type “{}”", page_words(step["text"].as_str().unwrap_or(""))),
        other => page_words(other),
    };
    if let Some(target) = target {
        line.push_str(&format!(": {target}"));
    }
    line
}

/// The card's facts, from the saved logins listed on that computer and the page's own names for
/// the controls. Refuses a login that is not there or not saved for `origin`.
fn facts(logins: &Value, described: &Value, args: &Value, origin: &str) -> Result<Value> {
    let saved = logins["logins"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut used: Vec<String> = Vec::new();
    for step in steps(args).iter().filter(|s| s["kind"] == "fill_secret") {
        let name = step["secret"]["name"].as_str().unwrap_or("");
        let Some(entry) = saved.iter().find(|e| e["name"] == name) else {
            bail!(
                "there is no saved login named `{}` on that computer. `credential_list` shows them; only the owner adds one, in HQ under Settings, Lockbox.",
                clip(name, 32)
            );
        };
        let listed = entry["origins"]
            .as_array()
            .is_some_and(|o| o.iter().any(|o| o == origin));
        if !listed {
            bail!(
                "login `{name}` is not saved for {origin}, so it cannot be typed there. Only the owner can add a site."
            );
        }
        let label = format!("{} ({name})", entry["label"].as_str().unwrap_or(""));
        if !used.contains(&label) {
            used.push(label);
        }
    }
    let lines: Vec<String> = steps(args)
        .iter()
        .map(|s| step_line(s, described))
        .collect();
    Ok(json!({ "site": origin, "logins": used, "steps": lines }))
}

/// Reads what the card needs from the computer and builds its facts.
pub(super) fn card_facts(
    host: &Host,
    args: &Value,
    profile: &str,
    tab: i64,
    origin: &str,
) -> Result<Value> {
    from_lockbox::may_travel(host, args)?;
    // A login in the Lockbox comes before one of the same name on that computer.
    let mut saved = crate::lockbox::logins::list("");
    if !from_lockbox::all_here(args) {
        let own = host
            .browser("browser.logins", &json!({}))
            .map_err(|e| host_error(host, &e))?;
        saved.extend(own["logins"].as_array().cloned().unwrap_or_default());
    }
    let logins = json!({ "logins": saved });
    let refs: Vec<&str> = steps(args)
        .iter()
        .filter_map(|s| s["ref"].as_str())
        .collect();
    let described = if refs.is_empty() {
        Value::Null
    } else {
        // Without the names the card still says the site, the login and what is done.
        host.browser(
            "browser.describe",
            &json!({ "profile": profile, "tab_id": tab, "refs": refs }),
        )
        .unwrap_or(Value::Null)
    };
    let mut facts = facts(&logins, &described, args, origin)?;
    if from_lockbox::one_yes_covers(args) {
        facts["covers"] = json!(true);
    }
    Ok(facts)
}

fn strings(value: &Value) -> Vec<&str> {
    value
        .as_array()
        .map(|l| l.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default()
}

/// The card's plain account of a sign-in, or `None` for any other call.
pub fn describe(args: &Value) -> Option<String> {
    let facts = args.get(CARD_ARG).filter(|_| types_a_login(args))?;
    let mut out = format!("Sign in to {}\n", facts["site"].as_str().unwrap_or(""));
    out.push_str(&format!(
        "Login: {}\n",
        strings(&facts["logins"]).join(", ")
    ));
    for (i, line) in strings(&facts["steps"]).iter().enumerate() {
        out.push_str(&format!("{}. {line}\n", i + 1));
    }
    out.push_str(
        "Names in quotes are the page's own words. The password is never shown to the model.",
    );
    if facts["covers"] == true {
        out.push_str(&format!(
            "\nYour yes covers signing in with this login for {} hours.",
            from_lockbox::OPEN_FOR.as_secs() / 3600
        ));
    }
    Some(out)
}

/// The same as label and value rows, for a closed card.
pub fn summary(args: &Value) -> Option<Vec<(&'static str, String)>> {
    let facts = args.get(CARD_ARG).filter(|_| types_a_login(args))?;
    Some(vec![
        ("Site", facts["site"].as_str().unwrap_or("").into()),
        ("Login", strings(&facts["logins"]).join(", ")),
        ("Steps", strings(&facts["steps"]).join("; ")),
    ])
}

/// `Sign in to app.example.com`, for the card's title.
pub fn title(args: &Value) -> Option<String> {
    let facts = args.get(CARD_ARG).filter(|_| types_a_login(args))?;
    let site = url::Url::parse(facts["site"].as_str()?).ok()?;
    Some(format!("HQ wants to sign in to {}", site.host_str()?))
}

#[cfg(test)]
mod tests;
