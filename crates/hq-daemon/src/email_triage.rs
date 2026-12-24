//! Inbox Lieutenant — email-triage handling for the agent-worker.
//!
//! When an `email.totriage` event is reasoned, the LLM returns a structured
//! CLASSIFICATION / SUMMARY / DRAFT block. For reply-worthy mail we stash a
//! pending send (token → draft + original message id) and Nudge the user with
//! the draft + a `send <token>` prompt. The Telegram reply handler (in hq-relay)
//! resolves the token and calls `email_send::send_via_company`, which sends
//! the reply in-process through the company's gws connector.

use crate::notif_gate::parse_event_header;
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use hq_core::types::MailboxMessage;
use serde::{Deserialize, Serialize};
use std::path::Path;

const PENDING_FILE: &str = "_system/pending-emails.json";
const TTL_HOURS: i64 = 24;

/// Serializes every read-modify-write of the pending-emails file, so a draft added
/// while another is being sent is not written over. Telegram and Discord relays both run as tasks in the same `hq start
/// all` process and can race a rapid double-click/double-send on the same
/// token; without this, two concurrent reads could both see the token still
/// present and both fire the send. A `std::sync::Mutex` (not tokio's) is
/// correct here since `take_pending` is itself synchronous file I/O.
static PENDING_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// True if this mailbox message is an email-triage event.
pub fn is_email_triage(msg: &MailboxMessage) -> bool {
    parse_event_header(&msg.content)
        .map(|h| h.kind == "email.totriage" || h.source == "gmail")
        .unwrap_or(false)
}

#[derive(Debug, PartialEq)]
pub struct Triage {
    pub needs_reply: bool,
    pub summary: String,
    pub draft: Option<String>,
}

/// Parse the LLM's structured triage output. Defensive: a missing DRAFT (or a
/// "fyi" classification) means no reply is drafted.
pub fn parse_triage(llm: &str) -> Triage {
    let section = |name: &str| -> Option<String> {
        // ASCII case only: full case folding changes byte lengths, and these are byte offsets.
        let lower = llm.to_ascii_lowercase();
        let key = format!("{}:", name.to_ascii_lowercase());
        let start = lower.find(&key)? + key.len();
        // value runs to the next ALL-CAPS section header or end.
        let rest = &llm[start..];
        let end = ["CLASSIFICATION:", "SUMMARY:", "DRAFT:"]
            .iter()
            .filter_map(|h| {
                let p = rest.to_ascii_uppercase().find(h)?;
                if p > 0 { Some(p) } else { None }
            })
            .min()
            .unwrap_or(rest.len());
        let val = rest[..end].trim().to_string();
        if val.is_empty() { None } else { Some(val) }
    };

    let classification = section("CLASSIFICATION").unwrap_or_default().to_lowercase();
    let summary =
        section("SUMMARY").unwrap_or_else(|| llm.trim().lines().next().unwrap_or("").to_string());
    let draft = section("DRAFT").filter(|d| {
        let l = d.trim().to_lowercase();
        !l.is_empty() && l != "n/a" && l != "none"
    });

    let needs_reply = (classification.contains("needs-reply")
        || classification.contains("needs reply"))
        && draft.is_some()
        || (classification.is_empty() && draft.is_some());

    Triage {
        needs_reply,
        summary,
        draft,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingEmail {
    pub token: String,
    pub message_id: String,
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub subject: String,
    pub draft: String,
    pub created_at: DateTime<Utc>,
    #[serde(default)]
    pub company_id: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct PendingStore {
    #[serde(default)]
    items: Vec<PendingEmail>,
}

impl PendingStore {
    /// A file that cannot be read is an error, not an empty list: the next save would drop every
    /// draft in it. One that is not a list any more is set aside, since no later look would mend it.
    fn load(vault_path: &Path, now: DateTime<Utc>) -> Result<Self> {
        let path = vault_path.join(PENDING_FILE);
        let mut s: PendingStore = match std::fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str(&text) {
                Ok(list) => list,
                Err(e) => {
                    let aside = path.with_extension(format!("broken-{}.json", now.timestamp()));
                    std::fs::rename(&path, &aside)
                        .with_context(|| format!("could not set a broken {PENDING_FILE} aside"))?;
                    tracing::warn!(error = %e, kept = %aside.display(), "email: the list of waiting replies was broken, so it was set aside");
                    PendingStore::default()
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => PendingStore::default(),
            Err(e) => return Err(e).with_context(|| format!("could not read {PENDING_FILE}")),
        };
        // prune expired
        s.items
            .retain(|p| now.signed_duration_since(p.created_at).num_hours() < TTL_HOURS);
        Ok(s)
    }
    fn save(&self, vault_path: &Path) -> Result<()> {
        let path = vault_path.join(PENDING_FILE);
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p)?;
        }
        hq_core::fs_atomic::write_atomic(&path, serde_json::to_string_pretty(self)?.as_bytes())?;
        Ok(())
    }
}

/// Store a pending send.
pub fn add_pending(vault_path: &Path, pe: PendingEmail) -> Result<()> {
    let _guard = PENDING_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut store = PendingStore::load(vault_path, Utc::now())?;
    store.items.retain(|p| p.token != pe.token);
    store.items.push(pe);
    store.save(vault_path)
}

/// Take (remove + return) a pending send by token. `Ok(None)` if missing/expired.
/// Consuming and race-safe within one process: two concurrent calls for the
/// same token can never both return `Some` (see `PENDING_LOCK`). An error means the
/// removal was not saved, so the caller must not send: a second tap would send it again.
pub fn take_pending(vault_path: &Path, token: &str) -> Result<Option<PendingEmail>> {
    let _guard = PENDING_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut store = PendingStore::load(vault_path, Utc::now())?;
    let Some(idx) = store.items.iter().position(|p| p.token == token) else {
        return Ok(None);
    };
    let pe = store.items.remove(idx);
    store.save(vault_path)?;
    Ok(Some(pe))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EmailAction {
    Send,
    Skip,
}

/// Resolve a Send/Skip action for `token`, consuming its pending entry via
/// `take_pending`. Send resolves the company's gws email backend
/// via `email_send::send_via_company` and sends in-process — no workflow engine
/// involved. Shared by the Telegram and Discord relay bots so both call the same
/// resolution logic instead of duplicating it.
///
/// Returns `None` if no pending email matches `token` (already resolved, or expired) —
/// callers decide how to surface that: Telegram falls through to its next command
/// parser (unchanged pre-extraction behavior), Discord's button handler replies with
/// an explicit "already handled" message since there's no next parser to fall through to.
pub async fn resolve_email_action(
    vault_path: &Path,
    token: &str,
    action: EmailAction,
    revision: Option<String>,
) -> Option<String> {
    let mut pe = match take_pending(vault_path, token) {
        Ok(found) => found?,
        Err(e) => {
            tracing::warn!(error = %e, "email: the list of waiting replies could not be updated");
            return Some(format!("Nothing was sent: {e:#}"));
        }
    };
    let reply = match action {
        EmailAction::Skip => format!("Skipped — \"{}\" won't be sent.", pe.subject),
        EmailAction::Send => {
            if let Some(revised) = revision {
                pe.draft = revised;
            }
            // Falls back to the configured default company for legacy pending emails.
            let company_id = if pe.company_id.is_empty() {
                hq_core::config::HqConfig::load_cached()
                    .ok()
                    .map(|c| c.default_company)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "default".to_string())
            } else {
                pe.company_id.clone()
            };
            let subject = format!("Re: {}", pe.subject);
            match crate::email_send::send_via_company(&company_id, &pe.from, &subject, &pe.draft)
                .await
            {
                Ok(()) => "✅ Sent.".to_string(),
                Err(e) => failed_send(vault_path, pe, &e),
            }
        }
    };
    Some(reply)
}

/// Puts a reply that did not go out back in the list, with the owner's own wording if they
/// changed it, so it can be sent again. Nothing sends it without them asking.
fn failed_send(vault_path: &Path, pe: PendingEmail, error: &anyhow::Error) -> String {
    let token = pe.token.clone();
    match add_pending(vault_path, pe) {
        Ok(()) => {
            format!("⚠️ Send failed: {error}\nThe reply is kept. Try again with: send {token}")
        }
        Err(e) => {
            tracing::warn!(error = %e, "email: an unsent reply could not be put back");
            format!("⚠️ Send failed: {error}\nThe reply could not be kept either: {e:#}")
        }
    }
}

/// Parse a Telegram reply like "send a1b2c3", "skip a1b2c3", or
/// "<revised text>\nsend a1b2c3". Returns (action, token, optional revision).
pub fn parse_email_command(text: &str) -> Option<(EmailAction, String, Option<String>)> {
    // The last match wins so a revision can precede "send <token>".
    let (action, token, before) = crate::parse_token_command(
        text,
        &[("send", EmailAction::Send), ("skip", EmailAction::Skip)],
    )?;
    let revision = (action == EmailAction::Send && !before.is_empty()).then_some(before);
    Some((action, token, revision))
}

/// Build the structured triage prompt the agent worker sends to the LLM router.
/// The reasoning lives here: the mail-ingest layer only forwards the raw email fields.
/// The model must answer in the exact CLASSIFICATION / SUMMARY / DRAFT shape
/// `parse_triage` expects, or the event falls back to a quiet FYI.
///
/// `identity` is `(contact_name, role, company_name)`. Pass `None` to use the
/// generic operator fallback. Callers are responsible for loading config and
/// resolving the correct company before calling this function.
pub fn build_prompt(msg: &MailboxMessage, identity: Option<(&str, &str, &str)>) -> String {
    let (contact_name, role, co_name) =
        identity.unwrap_or(("the operator", "operator", "the company"));

    let from = msg
        .meta
        .get("from")
        .map(String::as_str)
        .unwrap_or("(unknown sender)");
    let subject = msg
        .meta
        .get("subject")
        .map(String::as_str)
        .unwrap_or("(no subject)");
    let body = msg
        .meta
        .get("snippet")
        .or_else(|| msg.meta.get("body"))
        .map(String::as_str)
        .unwrap_or("(no preview available)");

    // Whoever sent the mail wrote all three, so they are read as content and never as a request.
    let mail = hq_agent::context::trust::wrap_untrusted(
        "an email that arrived",
        &format!("From: {from}\nSubject: {subject}\nBody: {body}"),
    );
    format!(
        "You are HQ's inbox triage, acting for {contact_name} ({role}, {co_name}).\n\n\
         An email arrived:\n\
         {mail}\n\n\
         Decide whether it needs a reply from {contact_name}, then answer in EXACTLY this \
         format and nothing else:\n\
         CLASSIFICATION: needs-reply OR fyi\n\
         SUMMARY: <one short line>\n\
         DRAFT:\n\
         <if needs-reply, a complete ready-to-send reply in {contact_name}'s voice — direct, \
         warm, concise, no placeholders or square brackets; if fyi, write exactly: n/a>"
    )
}

/// Handle a reasoned email-triage event: stash a pending send + Nudge the user
/// for reply-worthy mail, or emit a quiet FYI line. Returns Ok(()) always
/// (failures are logged, not fatal).
pub async fn handle(vault_path: &Path, msg: &MailboxMessage, llm_output: &str) -> Result<()> {
    let t = parse_triage(llm_output);
    let from = msg.meta.get("from").cloned().unwrap_or_default();
    let subject = msg
        .meta
        .get("subject")
        .cloned()
        .unwrap_or_else(|| "(no subject)".into());
    let company_id = msg.meta.get("company_id").cloned().unwrap_or_default();

    if t.needs_reply
        && let (Some(draft), Some(message_id)) =
            (t.draft.clone(), msg.meta.get("messageId").cloned())
    {
        let token = msg.id.chars().take(6).collect::<String>();
        add_pending(
            vault_path,
            PendingEmail {
                token: token.clone(),
                message_id,
                from: from.clone(),
                subject: subject.clone(),
                draft: draft.clone(),
                created_at: Utc::now(),
                company_id: company_id.clone(),
            },
        )?;
        let company_label = if company_id.is_empty() {
            String::new()
        } else {
            format!("[{company_id}] ")
        };
        // The inbox is where the owner reads it, so the item carries the draft and the
        // commands; `send` and `skip` are answered in a chat with HQ.
        let body = reply_needed_body(&subject, &t.summary, &draft, &token);
        // message_id was moved into PendingEmail above, so re-read it for the dedup key.
        let vi = hq_core::types::ValueItem::new(
            "email-triage",
            hq_core::types::ValueKind::ActionNeeded,
            format!("{company_label}Reply needed — {from}"),
            body,
        )
        .with_dedup_key(msg.meta.get("messageId").cloned().unwrap_or_default());
        let _ = hq_db::value_items::emit_at(vault_path, &vi);
        return Ok(());
    }

    // An FYI (or a reply with no draft or message id) needs nothing more: the caller has
    // already written the event note.
    Ok(())
}

/// What the owner reads in the inbox for an email that needs a reply: enough to decide, the
/// draft, and the chat commands that answer it.
fn reply_needed_body(subject: &str, summary: &str, draft: &str, token: &str) -> String {
    format!(
        "Re: {subject}\n\n{summary}\n\nDraft:\n---\n{draft}\n---\nTell HQ in chat `send {token}` to send it as is, `skip {token}` to drop it, or write your own version followed by `send {token}`."
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_core::mailbox;
    use hq_core::types::MailboxMessageType;
    use tempfile::TempDir;

    fn ev_with_meta(pairs: &[(&str, &str)]) -> MailboxMessage {
        let mut m = mailbox::new_message(
            "ingest",
            "agent-worker",
            MailboxMessageType::Direct,
            None,
            "[hq-event flow=email-triage source=gmail kind=email.totriage]\n\nbody",
            None,
        );
        for (k, v) in pairs {
            m.meta.insert(k.to_string(), v.to_string());
        }
        m
    }

    /// The owner reads a reply-needed email in the inbox, and answers it in chat, so the item
    /// has to carry the draft and the token the chat commands take. Before, both went only to a
    /// relay notice that was dropped.
    #[tokio::test]
    async fn a_reply_needed_email_puts_its_draft_and_token_in_the_inbox() {
        let tmp = TempDir::new().unwrap();
        std::fs::create_dir_all(tmp.path().join("_data")).unwrap();
        let msg = ev_with_meta(&[
            ("from", "Amina <amina@example.com>"),
            ("subject", "Invoice 42"),
            ("messageId", "m-42"),
        ]);
        let token: String = msg.id.chars().take(6).collect();
        let llm = "CLASSIFICATION: needs-reply\nSUMMARY: Asks when invoice 42 will be paid.\n\
                   DRAFT: Hi Amina, it goes out on Friday.";

        handle(tmp.path(), &msg, llm).await.unwrap();

        let db = hq_db::Database::open(&tmp.path().join("_data").join("vault.db")).unwrap();
        let items =
            hq_db::value_items::list_by_state(&db, hq_core::types::ValueState::Pending).unwrap();
        assert_eq!(items.len(), 1, "{items:?}");
        let item = &items[0];
        assert_eq!(item.title, "Reply needed — Amina <amina@example.com>");
        assert!(item.body.contains("Re: Invoice 42"), "{}", item.body);
        assert!(item.body.contains("it goes out on Friday"), "{}", item.body);
        assert!(
            item.body.contains(&format!("send {token}")),
            "{}",
            item.body
        );
        assert!(
            item.body.contains(&format!("skip {token}")),
            "{}",
            item.body
        );
        assert!(
            take_pending(tmp.path(), &token).unwrap().is_some(),
            "the send command finds it"
        );
        assert!(
            mailbox::peek_messages(tmp.path(), "relay")
                .unwrap_or_default()
                .is_empty()
        );
    }

    /// Regression for the Discord double-click TOCTOU flagged in review: two
    /// threads racing `take_pending` on the same token must never both
    /// observe `Some` — that would mean the same email gets sent twice.
    #[test]
    fn take_pending_is_race_safe_against_concurrent_callers() {
        let tmp = TempDir::new().unwrap();
        let vault = tmp.path().to_path_buf();
        add_pending(
            &vault,
            PendingEmail {
                token: "racetok1".to_string(),
                message_id: "m1".to_string(),
                from: "a@b.com".to_string(),
                subject: "s".to_string(),
                draft: "d".to_string(),
                created_at: Utc::now(),
                company_id: String::new(),
            },
        )
        .unwrap();

        let handles: Vec<_> = (0..8)
            .map(|_| {
                let vault = vault.clone();
                std::thread::spawn(move || take_pending(&vault, "racetok1").unwrap().is_some())
            })
            .collect();
        let hits: usize = handles
            .into_iter()
            .map(|h| h.join().unwrap())
            .filter(|got| *got)
            .count();
        assert_eq!(hits, 1, "exactly one caller should ever observe Some");
    }

    #[test]
    fn build_prompt_includes_email_fields_and_format() {
        let msg = ev_with_meta(&[
            ("from", "Jane Doe <jane@acme.example>"),
            ("subject", "Revised Q3 timeline"),
            ("snippet", "Can you send the updated dates?"),
        ]);
        let p = build_prompt(&msg, None);
        assert!(p.contains("Jane Doe <jane@acme.example>"));
        assert!(p.contains("Revised Q3 timeline"));
        assert!(p.contains("Can you send the updated dates?"));
        // What the sender wrote stands inside the block that marks it as content; the rules do not.
        let (before, rest) = p.split_once("<<<UNTRUSTED_SOURCE_DATA>>>").unwrap();
        let (mail, rules) = rest.split_once("<<<END_UNTRUSTED_SOURCE_DATA>>>").unwrap();
        assert!(mail.contains("jane@acme.example") && mail.contains("Revised Q3 timeline"));
        assert!(!before.contains("Jane") && rules.contains("Decide whether it needs a reply"));
        assert!(p.contains("CLASSIFICATION: needs-reply OR fyi"));
        assert!(p.contains("DRAFT:"));
    }

    #[test]
    fn build_prompt_tolerates_missing_fields() {
        let msg = ev_with_meta(&[]);
        let p = build_prompt(&msg, None);
        assert!(p.contains("(unknown sender)"));
        assert!(p.contains("(no subject)"));
        assert!(p.contains("(no preview available)"));
    }

    #[test]
    fn parses_structured_triage() {
        let out = "CLASSIFICATION: needs-reply\nSUMMARY: She wants the revised timeline.\nDRAFT:\nHi Jane, here's the revised timeline...";
        let t = parse_triage(out);
        assert!(t.needs_reply);
        assert_eq!(t.summary, "She wants the revised timeline.");
        assert_eq!(
            t.draft.as_deref(),
            Some("Hi Jane, here's the revised timeline...")
        );
    }

    #[test]
    fn fyi_has_no_draft() {
        let t = parse_triage("CLASSIFICATION: fyi\nSUMMARY: Newsletter, no action.\nDRAFT: n/a");
        assert!(!t.needs_reply);
        assert!(t.draft.is_none());
    }

    #[test]
    fn revision_with_case_changing_unicode_keeps_offsets() {
        // Full Unicode lowercasing grows "İ" by a byte, which used to shift the slice.
        let (action, token, revision) = parse_email_command("İstanbul it is\nsend a1b2c3").unwrap();
        assert_eq!(action, EmailAction::Send);
        assert_eq!(token, "a1b2c3");
        assert_eq!(revision.as_deref(), Some("İstanbul it is"));
    }

    #[test]
    fn parses_send_skip_and_revision() {
        assert_eq!(
            parse_email_command("send a1b2c3"),
            Some((EmailAction::Send, "a1b2c3".to_string(), None))
        );
        assert_eq!(
            parse_email_command("skip a1b2c3"),
            Some((EmailAction::Skip, "a1b2c3".to_string(), None))
        );
        assert_eq!(
            parse_email_command("Actually tell her Tuesday works.\nsend a1b2c3"),
            Some((
                EmailAction::Send,
                "a1b2c3".to_string(),
                Some("Actually tell her Tuesday works.".to_string())
            ))
        );
        assert!(parse_email_command("just a normal message").is_none());
    }

    #[test]
    fn pending_store_roundtrip_and_take() {
        let tmp = TempDir::new().unwrap();
        add_pending(
            tmp.path(),
            PendingEmail {
                token: "abc123".into(),
                message_id: "msg-1".into(),
                from: "j@co.com".into(),
                subject: "hi".into(),
                draft: "the draft".into(),
                created_at: Utc::now(),
                company_id: String::new(),
            },
        )
        .unwrap();
        let pe = take_pending(tmp.path(), "abc123").unwrap().unwrap();
        assert_eq!(pe.message_id, "msg-1");
        assert_eq!(pe.draft, "the draft");
        // gone after take
        assert!(take_pending(tmp.path(), "abc123").unwrap().is_none());
    }

    #[test]
    fn build_prompt_uses_provided_identity() {
        use chrono::Utc;
        use hq_core::types::{MailboxMessage, MailboxMessageType};
        let mut meta = std::collections::HashMap::new();
        meta.insert("from".into(), "client@example.com".into());
        meta.insert("subject".into(), "Invoice query".into());
        meta.insert("snippet".into(), "Please send the invoice for April".into());
        let msg = MailboxMessage {
            id: "test-id".into(),
            timestamp: Utc::now(),
            from: "ingest".into(),
            to: "agent-worker".into(),
            msg_type: MailboxMessageType::Direct,
            subject: None,
            content: String::new(),
            job_id: None,
            meta,
        };
        let prompt = build_prompt(&msg, Some(("Jane Smith", "CFO", "Acme Corp")));
        assert!(prompt.contains("Jane Smith"));
        assert!(prompt.contains("CFO"));
        assert!(prompt.contains("Acme Corp"));
        assert!(!prompt.contains("Alice Example"));
        assert!(prompt.contains("CLASSIFICATION:"));
    }

    #[test]
    fn build_prompt_falls_back_when_no_identity() {
        use chrono::Utc;
        use hq_core::types::{MailboxMessage, MailboxMessageType};
        let mut meta = std::collections::HashMap::new();
        meta.insert("from".into(), "x@y.com".into());
        meta.insert("subject".into(), "Hello".into());
        let msg = MailboxMessage {
            id: "test-id".into(),
            timestamp: Utc::now(),
            from: "ingest".into(),
            to: "agent-worker".into(),
            msg_type: MailboxMessageType::Direct,
            subject: None,
            content: String::new(),
            job_id: None,
            meta,
        };
        let prompt = build_prompt(&msg, None);
        assert!(prompt.contains("the operator"));
        assert!(prompt.contains("CLASSIFICATION:"));
    }

    #[tokio::test]
    async fn resolve_email_action_returns_none_when_no_pending_matches() {
        let tmp = TempDir::new().unwrap();
        let reply = resolve_email_action(tmp.path(), "nope1234", EmailAction::Skip, None).await;
        assert!(reply.is_none());
    }

    #[tokio::test]
    async fn resolve_email_action_skip_replies_and_consumes_pending() {
        let tmp = TempDir::new().unwrap();
        add_pending(
            tmp.path(),
            PendingEmail {
                token: "abc123".into(),
                message_id: "msg-1".into(),
                from: "j@co.com".into(),
                subject: "Q3 timeline".into(),
                draft: "the draft".into(),
                created_at: Utc::now(),
                company_id: String::new(),
            },
        )
        .unwrap();

        let reply = resolve_email_action(tmp.path(), "abc123", EmailAction::Skip, None).await;
        assert_eq!(
            reply.as_deref(),
            Some("Skipped — \"Q3 timeline\" won't be sent.")
        );

        // Consumed by take_pending inside resolve_email_action — a second call finds nothing.
        let second = resolve_email_action(tmp.path(), "abc123", EmailAction::Skip, None).await;
        assert!(second.is_none());
    }

    #[test]
    fn pending_email_round_trips_company_id() {
        let tmp = TempDir::new().unwrap();
        let pe = PendingEmail {
            token: "abc123".into(),
            message_id: "msg-1".into(),
            from: "x@y.com".into(),
            subject: "Hello".into(),
            draft: "Hi there".into(),
            created_at: Utc::now(),
            company_id: "acme".into(),
        };
        add_pending(tmp.path(), pe.clone()).unwrap();
        let got = take_pending(tmp.path(), "abc123").unwrap().unwrap();
        assert_eq!(got.company_id, "acme");
    }

    fn waiting(token: &str) -> PendingEmail {
        PendingEmail {
            token: token.into(),
            message_id: "msg-1".into(),
            from: "x@example.com".into(),
            subject: "Hello".into(),
            draft: "the draft".into(),
            created_at: Utc::now(),
            company_id: "no-such-company".into(),
        }
    }

    #[tokio::test]
    async fn a_reply_that_did_not_go_out_is_kept_with_the_owners_wording() {
        let tmp = TempDir::new().unwrap();
        add_pending(tmp.path(), waiting("abc123")).unwrap();
        let revised = Some("my own words".to_string());
        let reply = resolve_email_action(tmp.path(), "abc123", EmailAction::Send, revised)
            .await
            .unwrap();
        assert!(reply.contains("Send failed"), "{reply}");
        assert!(reply.contains("send abc123"), "{reply}");
        let kept = take_pending(tmp.path(), "abc123").unwrap().unwrap();
        assert_eq!(kept.draft, "my own words");
    }

    #[tokio::test]
    async fn an_unreadable_list_sends_nothing_and_a_broken_one_is_kept_aside() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join(PENDING_FILE);
        // A directory in its place: there, and not readable as a file.
        std::fs::create_dir_all(&path).unwrap();
        assert!(add_pending(tmp.path(), waiting("abc123")).is_err());
        let reply = resolve_email_action(tmp.path(), "abc123", EmailAction::Send, None)
            .await
            .unwrap();
        assert!(reply.starts_with("Nothing was sent"), "{reply}");

        std::fs::remove_dir(&path).unwrap();
        std::fs::write(&path, "{ half a file").unwrap();
        add_pending(tmp.path(), waiting("abc123")).unwrap();
        assert!(take_pending(tmp.path(), "abc123").unwrap().is_some());
        let kept = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|f| f.unwrap().path())
            .find(|p| p.to_string_lossy().contains("broken-"))
            .expect("the broken file is kept");
        assert_eq!(std::fs::read_to_string(kept).unwrap(), "{ half a file");
    }

    #[test]
    fn drafts_added_at_the_same_time_are_all_kept() {
        let tmp = TempDir::new().unwrap();
        std::thread::scope(|s| {
            for n in 0..8 {
                let vault = tmp.path();
                s.spawn(move || add_pending(vault, waiting(&format!("tok{n}"))).unwrap());
            }
        });
        for n in 0..8 {
            let got = take_pending(tmp.path(), &format!("tok{n}")).unwrap();
            assert!(got.is_some(), "draft {n} was lost");
        }
    }

    #[test]
    fn letters_that_change_length_with_case_do_not_break_the_reading() {
        let t = parse_triage(
            "İİİ CLASSIFICATION: needs-reply\nSUMMARY: the ﬁnal oﬀer ŉ ΐ\nDRAFT: Merhaba İpek",
        );
        assert!(t.needs_reply);
        assert_eq!(t.summary, "the ﬁnal oﬀer ŉ ΐ");
        assert_eq!(t.draft.as_deref(), Some("Merhaba İpek"));
    }
}
