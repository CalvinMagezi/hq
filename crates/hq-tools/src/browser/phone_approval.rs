//! Looking at a sign-in page in the owner's Chrome while it waits for their phone
//! (`sign_in_wait`, `hq_core::sign_in_prompt`). Only reads, and only the pages of the identity
//! providers on that list.

use anyhow::{Result, anyhow, bail};
use hq_core::sign_in_prompt::{PageSignIn, page_address, provider_host, provider_of, read};
use serde_json::{Value, json};

use super::{host_error, live_profile, only_chrome_host, without_reserved, word};
use crate::agent_host::{Host, blocking};

/// The most page text one look reads: a sign-in page is short.
const PAGE_CHARS: u64 = 6000;
/// What the reply to a page read says when the page waits for the owner's phone.
const HINT: &str = "This sign-in waits for the owner's phone. Call `sign_in_wait` now (load it with tool_search if needed): it shows them the number on their phone, waits, and tells you when the page moves on.";

/// Where one look landed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Seen {
    /// The tab is on an identity provider's sign-in page, and this is what it says.
    SignIn {
        site: &'static str,
        state: PageSignIn,
    },
    /// The tab left those pages, or was closed.
    Gone,
}

/// The tab to watch: the one named, else one on a sign-in page, the active one first.
fn pick_tab(tabs: &Value, wanted: Option<i64>) -> Option<(i64, String)> {
    let list = tabs["tabs"].as_array()?;
    let url_of = |t: &Value| t["url"].as_str().unwrap_or("").to_string();
    let tab = match wanted {
        Some(id) => list.iter().find(|t| t["id"].as_i64() == Some(id)),
        None => {
            let mut signing = list.iter().filter(|t| provider_of(&url_of(t)).is_some());
            let first = signing.clone().next();
            signing.find(|t| t["active"] == json!(true)).or(first)
        }
    }?;
    Some((tab["id"].as_i64()?, url_of(tab)))
}

fn look_on(host: &Host, profile: &str, tab: i64) -> Result<Seen> {
    let listed = host
        .browser("browser.tabs", &json!({ "profile": profile }))
        .map_err(|e| host_error(host, &e))?;
    let Some((_, url)) = pick_tab(&listed, Some(tab)) else {
        return Ok(Seen::Gone);
    };
    let Some(site) = provider_of(&url) else {
        return Ok(Seen::Gone);
    };
    let page = host
        .browser(
            "browser.look",
            &json!({ "profile": profile, "tab_id": tab, "max_chars": PAGE_CHARS }),
        )
        .map_err(|e| host_error(host, &e))?;
    let text = page["text"].as_str().unwrap_or("");
    // The tab may have moved on between the list and the look.
    if page_address(text).is_some_and(|u| provider_of(u).is_none()) {
        return Ok(Seen::Gone);
    }
    Ok(Seen::SignIn {
        site,
        state: read(text),
    })
}

/// Looks at the sign-in page. The first call finds the computer, profile and tab and writes them
/// into `args`, so every later call watches the same tab.
pub async fn look_at_sign_in(args: &mut Value) -> Result<Seen> {
    let mut pinned = without_reserved(args);
    let (seen, pinned) = blocking(move || {
        let named = word(&pinned, "host");
        let host = if named.is_empty() {
            only_chrome_host()?
        } else {
            crate::agent_host::host(Some(&named))?
        };
        let profile = live_profile(&host, &pinned)?;
        if pinned.get("tab_id").and_then(Value::as_i64).is_none() {
            let listed = host
                .browser("browser.tabs", &json!({ "profile": profile }))
                .map_err(|e| host_error(&host, &e))?;
            let Some((tab, _)) = pick_tab(&listed, None) else {
                bail!("No tab in that Chrome is on a Microsoft, Google or GitHub sign-in page.");
            };
            pinned["tab_id"] = json!(tab);
        }
        let tab = pinned["tab_id"]
            .as_i64()
            .ok_or_else(|| anyhow!("tab_id is a number from `tabs`."))?;
        pinned["host"] = json!(host.name());
        pinned["profile"] = json!(profile);
        let seen = look_on(&host, &profile, tab)?;
        Ok::<_, anyhow::Error>((seen, pinned))
    })
    .await??;
    *args = pinned;
    Ok(seen)
}

/// Adds the hint to a `look`, `changes`, `act` or `act_batch` reply whose page waits for the
/// phone. `acted_on` is the site an act was pinned to, for a reply that names no address.
pub(super) fn hint(raw: &Value, acted_on: &str, reply: &mut Value) {
    let added = raw["diff"]["added"].as_array().map(|a| {
        a.iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("\n")
    });
    let Some(lines) = raw["text"].as_str().map(str::to_string).or(added) else {
        return;
    };
    let url = page_address(&lines)
        .or_else(|| raw["diff"]["url"]["to"].as_str())
        .unwrap_or(acted_on);
    // A bare origin has no path, and this only suggests the call that checks the whole address.
    if provider_host(url).is_some() && matches!(read(&lines), PageSignIn::Waiting { .. }) {
        reply["sign_in"] = json!(HINT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tabs() -> Value {
        json!({ "tabs": [
            { "id": 1, "active": true, "url": "https://example.com/" },
            { "id": 2, "active": false, "url": "https://login.microsoftonline.com/a" },
            { "id": 3, "active": false, "url": "https://accounts.google.com/v3/signin/challenge/dp" },
        ]})
    }

    #[test]
    fn a_sign_in_tab_is_found_without_being_named() {
        assert_eq!(pick_tab(&tabs(), None).unwrap().0, 2);
        assert_eq!(pick_tab(&tabs(), Some(3)).unwrap().0, 3);
        assert!(pick_tab(&tabs(), Some(9)).is_none());
        assert!(pick_tab(&json!({ "tabs": [] }), None).is_none());
    }

    #[test]
    fn a_read_of_a_waiting_page_says_what_to_call() {
        let words = "text \"Open your Authenticator app, and enter the number shown to sign in.\"\ntext \"31\"";
        let read_of = |url: &str| json!({ "text": format!("page {url} \"Sign in\"\n{words}") });
        let mut reply = json!({});
        hint(
            &read_of("https://login.microsoftonline.com/x"),
            "",
            &mut reply,
        );
        assert!(reply["sign_in"].as_str().unwrap().contains("sign_in_wait"));
        // The same words on a page anyone can write say nothing.
        let mut reply = json!({});
        hint(&read_of("https://example.com/"), "", &mut reply);
        assert_eq!(reply, json!({}));
        // An act reply names no address: the site the act was pinned to stands in.
        let acted = json!({ "diff": { "added": words.lines().collect::<Vec<_>>() } });
        let mut reply = json!({});
        hint(&acted, "https://login.live.com", &mut reply);
        assert!(reply["sign_in"].is_string());
    }
}
