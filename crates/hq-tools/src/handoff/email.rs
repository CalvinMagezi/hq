//! The tap on an email handoff: save it as a draft in the owner's Gmail through `gws`.
//!
//! This only ever creates a draft. HQ has no path here that sends: the `gws` words are fixed
//! (`gmail users drafts create`), the message is built from the checked payload, and the owner reads
//! the draft in Gmail and presses Send there. A test pins that no send word appears in the call.

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use hq_core::handoff;
use hq_db::handoffs::Handoff;
use serde_json::{Value, json};

/// Where a draft goes. The real one runs `gws`; a test swaps in a recorder.
#[async_trait]
pub trait Drafts: Send + Sync {
    /// Saves a message (RFC 5322 text) as a draft and returns the draft's id.
    async fn create(&self, message: &str) -> Result<String>;
}

/// Drafts through the `gws` command line tool on this machine.
pub struct GwsDrafts;

/// The arguments of the one `gws` call that makes a draft. Fixed words, the message as base64url.
pub fn gws_args(message: &str) -> Vec<String> {
    let raw = URL_SAFE_NO_PAD.encode(message.as_bytes());
    vec![
        "gmail".into(),
        "users".into(),
        "drafts".into(),
        "create".into(),
        "--params".into(),
        json!({ "userId": "me" }).to_string(),
        "--json".into(),
        json!({ "message": { "raw": raw } }).to_string(),
    ]
}

#[async_trait]
impl Drafts for GwsDrafts {
    async fn create(&self, message: &str) -> Result<String> {
        let out = tokio::process::Command::new(hq_core::paths::resolve_gws_binary())
            .args(gws_args(message))
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .output()
            .await
            .context("the gws tool is not available on this machine, so no draft was saved")?;
        let stdout = String::from_utf8_lossy(&out.stdout);
        if !out.status.success() {
            let why = String::from_utf8_lossy(&out.stderr);
            let why = why.trim();
            let why: String = if why.is_empty() {
                stdout.trim().chars().take(300).collect()
            } else {
                why.chars().take(300).collect()
            };
            bail!("Gmail did not save the draft: {why}");
        }
        let id = serde_json::from_str::<Value>(&stdout)
            .ok()
            .and_then(|v| v.get("id").and_then(Value::as_str).map(str::to_string))
            .ok_or_else(|| anyhow::anyhow!("Gmail answered without a draft id; check Drafts"))?;
        Ok(id)
    }
}

fn text(payload: &Value, key: &str) -> String {
    payload
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn list(payload: &Value, key: &str) -> Vec<String> {
    payload
        .get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// A subject as a header value: as is when it is plain ASCII, else RFC 2047 encoded words.
fn header_subject(subject: &str) -> String {
    if subject.is_ascii() {
        return subject.to_string();
    }
    let mut words: Vec<String> = Vec::new();
    let mut chunk = String::new();
    for ch in subject.chars() {
        if chunk.len() + ch.len_utf8() > 30 {
            words.push(std::mem::take(&mut chunk));
        }
        chunk.push(ch);
    }
    if !chunk.is_empty() {
        words.push(chunk);
    }
    words
        .iter()
        .map(|w| format!("=?UTF-8?B?{}?=", STANDARD.encode(w.as_bytes())))
        .collect::<Vec<_>>()
        .join("\r\n ")
}

/// The message, built from the staged payload and checked again: a payload that no longer passes
/// the same address and subject rules is refused, however it got into the table.
pub fn build_message(payload: &Value) -> Result<String> {
    let to = handoff::clean_addresses(list(payload, "to").iter().map(String::as_str), "to")
        .map_err(anyhow::Error::msg)?;
    if to.is_empty() {
        bail!("the draft has no recipient");
    }
    let cc = handoff::clean_addresses(list(payload, "cc").iter().map(String::as_str), "cc")
        .map_err(anyhow::Error::msg)?;
    let subject = handoff::clean_subject(&text(payload, "subject")).map_err(anyhow::Error::msg)?;
    let body = text(payload, "body");
    if body.trim().is_empty() || body.chars().count() > handoff::MAX_EMAIL_BODY {
        bail!("the draft body is empty or too long");
    }
    let mut m = String::new();
    m.push_str(&format!("To: {}\r\n", to.join(", ")));
    if !cc.is_empty() {
        m.push_str(&format!("Cc: {}\r\n", cc.join(", ")));
    }
    m.push_str(&format!("Subject: {}\r\n", header_subject(&subject)));
    m.push_str("MIME-Version: 1.0\r\n");
    m.push_str("Content-Type: text/plain; charset=UTF-8\r\n");
    m.push_str("Content-Transfer-Encoding: base64\r\n\r\n");
    let encoded = STANDARD.encode(body.trim().replace("\r\n", "\n").as_bytes());
    for line in encoded.as_bytes().chunks(76) {
        m.push_str(std::str::from_utf8(line).unwrap_or_default());
        m.push_str("\r\n");
    }
    Ok(m)
}

/// What the tap does for an email: save the draft, and say where to find it.
pub async fn save_draft(h: &Handoff, drafts: &dyn Drafts) -> Result<String> {
    let message = build_message(&h.payload)?;
    drafts.create(&message).await?;
    Ok(
        "Saved as a draft in your Gmail. Nothing was sent: open Drafts, read it and press Send."
            .into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn payload() -> Value {
        json!({
            "to": ["a@example.com"],
            "cc": ["c@example.com"],
            "subject": "Q4 plan",
            "body": "Hello,\nHere is the plan.\n"
        })
    }

    #[test]
    fn the_message_has_its_headers_and_a_base64_body() {
        let m = build_message(&payload()).unwrap();
        assert!(m.starts_with("To: a@example.com\r\nCc: c@example.com\r\nSubject: Q4 plan\r\n"));
        let (_, body) = m.split_once("\r\n\r\n").unwrap();
        let decoded = STANDARD.decode(body.replace("\r\n", "")).unwrap();
        assert_eq!(
            String::from_utf8(decoded).unwrap(),
            "Hello,\nHere is the plan."
        );
    }

    #[test]
    fn a_non_ascii_subject_is_encoded_and_no_line_is_too_long() {
        let mut p = payload();
        p["subject"] = json!("Réunion du comité d'évaluation des offres pour le trimestre");
        let m = build_message(&p).unwrap();
        let head = m.split("\r\n\r\n").next().unwrap();
        assert!(head.contains("=?UTF-8?B?"));
        assert!(m.lines().all(|l| l.len() <= 78), "{m}");
    }

    #[test]
    fn a_payload_that_breaks_the_rules_is_refused_at_the_tap() {
        let mut p = payload();
        p["to"] = json!(["a@example.com\r\nBcc: x@example.com"]);
        assert!(build_message(&p).is_err());
        let mut p = payload();
        p["to"] = json!([]);
        assert!(build_message(&p).is_err());
        let mut p = payload();
        p["subject"] = json!("hi\u{7}there");
        assert!(build_message(&p).is_err());
        // Line breaks fold into spaces, so no header can start on a new line.
        p["subject"] = json!("hi\r\nBcc: x@example.com");
        let m = build_message(&p).unwrap();
        assert!(
            !m.split("\r\n\r\n")
                .next()
                .unwrap()
                .lines()
                .any(|l| l.starts_with("Bcc:"))
        );
    }

    #[test]
    fn the_gws_call_makes_a_draft_and_names_no_send_word() {
        let args = gws_args("To: a@example.com\r\n\r\nx");
        assert_eq!(&args[..4], ["gmail", "users", "drafts", "create"]);
        for word in [
            "send",
            "+send",
            "reply",
            "+reply",
            "+reply-all",
            "forward",
            "+forward",
        ] {
            assert!(!args.iter().any(|a| a == word), "{word}");
        }
        let body: Value = serde_json::from_str(&args[7]).unwrap();
        let raw = body["message"]["raw"].as_str().unwrap();
        let back = URL_SAFE_NO_PAD.decode(raw).unwrap();
        assert!(
            String::from_utf8(back)
                .unwrap()
                .starts_with("To: a@example.com")
        );
    }

    struct Recorder(Mutex<Vec<String>>);

    #[async_trait]
    impl Drafts for Recorder {
        async fn create(&self, message: &str) -> Result<String> {
            self.0.lock().unwrap().push(message.to_string());
            Ok("r1".into())
        }
    }

    struct Down;

    #[async_trait]
    impl Drafts for Down {
        async fn create(&self, _: &str) -> Result<String> {
            bail!("Gmail did not save the draft: not signed in")
        }
    }

    fn handoff(payload: Value) -> Handoff {
        Handoff {
            id: "h".into(),
            kind: handoff::Kind::Email,
            title: "t".into(),
            summary: "s".into(),
            assumptions: vec![],
            staged_path: None,
            target_path: None,
            replace_target: false,
            payload,
            project: None,
            stage_key: None,
            staged_by: "chat".into(),
            tainted: false,
            state: handoff::State::Staged,
            item_id: None,
            created_at: 1,
            decided_at: None,
            result: None,
        }
    }

    #[tokio::test]
    async fn the_tap_saves_one_draft_and_says_nothing_was_sent() {
        let r = Recorder(Mutex::new(Vec::new()));
        let line = save_draft(&handoff(payload()), &r).await.unwrap();
        assert!(line.contains("Nothing was sent"));
        assert_eq!(r.0.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_down_mailbox_is_an_error_the_owner_can_retry() {
        let e = save_draft(&handoff(payload()), &Down).await.unwrap_err();
        assert!(e.to_string().contains("not signed in"));
    }
}
