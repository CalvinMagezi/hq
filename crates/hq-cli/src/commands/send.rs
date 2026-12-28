//! `hq send`: put text on the Send page of the owner's HQ, to copy on another device
//! (`docs/SEND_TO_DEVICES.md`).
//!
//! The text is what is given, else what is piped in, else what is on this computer's clipboard. It
//! goes to the HQ this computer is paired with; on the HQ's own machine it is put there directly. It
//! only sends: nothing here reads what is waiting.

use std::io::{IsTerminal, Read};
use std::process::Command;
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use hq_core::config::HqConfig;
use serde_json::{Value, json};

/// A little over what HQ takes, so a too long text is refused by HQ in its own words.
const READ_LIMIT: u64 = 64 * 1024;
const TIMEOUT: Duration = Duration::from_secs(30);

pub async fn run(config: &HqConfig, words: &[String], secret: bool) -> Result<()> {
    let text = text_to_send(words)?;
    let env = |k| std::env::var(k).ok().filter(|v| !v.is_empty());
    let hubs = hq_db::bridge_setup::hub_remotes(&hq_db::bridge_setup::setups_of(config));
    // A helper is itself first, so the owner sees which helper sent it.
    if let Some(key) = env(hq_host::SESSION_TOKEN_ENV) {
        let url = env(hq_host::SESSION_URL_ENV)
            .context("this helper was started by an older HQ and cannot send")?;
        to_hub(&url, &key, &text, secret).await?;
    } else if let Some(file) = env(hq_host::SESSION_FILE_ENV) {
        let held = std::fs::read_to_string(&file).context("this helper's HQ connection")?;
        let (url, key) = hq_host::endpoint_in(&held).context("this helper has no HQ connection")?;
        to_hub(&url, &key, &text, secret).await?;
    } else {
        match hubs.as_slice() {
            [] => here(config, &text, secret)?,
            [hub] => {
                to_hub(
                    &hub.url,
                    hub.api_key.as_deref().unwrap_or_default(),
                    &text,
                    secret,
                )
                .await?
            }
            _ => bail!(
                "this computer is paired with more than one HQ, so it is not clear which to send to"
            ),
        }
    }
    let kept = if secret { "10 minutes" } else { "24 hours" };
    println!(
        "Sent {} characters. Open Send in HQ on your other device to copy it. It is removed after {kept}.",
        text.trim_end_matches(['\n', '\r']).chars().count()
    );
    Ok(())
}

fn text_to_send(words: &[String]) -> Result<String> {
    if !words.is_empty() {
        return Ok(words.join(" "));
    }
    if !std::io::stdin().is_terminal() {
        let mut text = String::new();
        std::io::stdin()
            .take(READ_LIMIT)
            .read_to_string(&mut text)
            .context("what was piped in is not text")?;
        return Ok(text);
    }
    clipboard().context("nothing to send: pipe text in, or write it after `hq send`")
}

/// What is on this computer's clipboard, by the system's own command.
fn clipboard() -> Result<String> {
    #[cfg(target_os = "macos")]
    let tries: &[&[&str]] = &[&["/usr/bin/pbpaste"]];
    #[cfg(target_os = "windows")]
    let tries: &[&[&str]] = &[&["powershell", "-NoProfile", "-Command", "Get-Clipboard -Raw"]];
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let tries: &[&[&str]] = &[
        &["wl-paste", "--no-newline"],
        &["xclip", "-selection", "clipboard", "-o"],
        &["xsel", "--clipboard", "--output"],
    ];
    for t in tries {
        // Without a locale, `pbpaste` garbles anything that is not plain English.
        let Ok(out) = Command::new(t[0])
            .args(&t[1..])
            .env("LC_CTYPE", "UTF-8")
            .output()
        else {
            continue;
        };
        if out.status.success() {
            return String::from_utf8(out.stdout).context("what was copied is not text");
        }
    }
    bail!("this computer's clipboard could not be read")
}

/// Asks the HQ this computer is paired with, through the same tool an agent uses.
async fn to_hub(url: &str, key: &str, text: &str, secret: bool) -> Result<()> {
    let body = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "hq_call", "arguments": {
            "tool": hq_tools::send_to_devices::TOOL,
            "args": {"text": text, "secret": secret},
        } }
    });
    let reply: Value = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(TIMEOUT)
        .build()?
        .post(url)
        .bearer_auth(key)
        .json(&body)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("HQ could not be reached: {}", e.without_url()))?
        .json()
        .await
        .context("HQ's answer was not understood")?;
    refusal(&reply).map_or(Ok(()), |why| bail!("HQ did not take it: {why}"))
}

/// Why HQ did not take it, if it did not.
fn refusal(reply: &Value) -> Option<String> {
    if let Some(why) = reply.pointer("/error/message").and_then(Value::as_str) {
        return Some(why.to_string());
    }
    let said = reply
        .pointer("/result/content/0/text")
        .and_then(Value::as_str);
    if reply.pointer("/result/isError") == Some(&Value::Bool(true)) || said.is_none() {
        return Some(said.unwrap_or("its answer was not understood").to_string());
    }
    None
}

/// On the HQ's own machine there is nobody to ask: the owner is at its terminal.
#[cfg(unix)]
fn here(config: &HqConfig, text: &str, secret: bool) -> Result<()> {
    let db = hq_db::Database::open(&config.db_path())?;
    let lockbox = hq_lockbox::installed()?;
    hq_tools::send_to_devices::send(&db, &lockbox, &hq_lockbox::Who::Owner, text, secret)?;
    Ok(())
}

#[cfg(not(unix))]
fn here(_config: &HqConfig, _text: &str, _secret: bool) -> Result<()> {
    bail!("pair this computer with your HQ first: `hq send` sends to it")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_is_never_read_as_sent() {
        let taken = json!({"result": {"content": [{"type": "text", "text": "{\"sent\":true}"}]}});
        assert_eq!(refusal(&taken), None);
        for bad in [
            json!({"error": {"message": "no such tool"}}),
            json!({"result": {"isError": true, "content": [{"type": "text", "text": "shut"}]}}),
            json!({}),
        ] {
            assert!(refusal(&bad).is_some(), "{bad}");
        }
    }
}
