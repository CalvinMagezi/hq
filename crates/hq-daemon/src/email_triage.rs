//! Inbox Lieutenant — email-triage handling for the agent-worker.
//!
//! When an `email.totriage` event is reasoned, the LLM returns a structured
//! CLASSIFICATION / SUMMARY / DRAFT block. For reply-worthy mail the draft is kept in
//! `hq_tools::email_reply` and one request goes to Needs you, where Approve sends it.

use crate::notif_gate::parse_event_header;
use anyhow::Result;
use chrono::Utc;
use hq_core::types::MailboxMessage;
use hq_tools::email_reply;
use std::path::Path;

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

/// Handle a reasoned email-triage event: keep the draft and raise a request for reply-worthy
/// mail, or do nothing more. Returns Ok(()) always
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
        email_reply::keep(
            vault_path,
            email_reply::PendingEmail {
                message_id: message_id.clone(),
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
        let body = reply_needed_body(&from, &subject, &t.summary, &draft);
        let vi = hq_core::types::ValueItem::new(
            email_reply::SOURCE,
            hq_core::types::ValueKind::ActionNeeded,
            format!("{company_label}Reply needed: {from}"),
            body,
        )
        .with_dedup_key(message_id);
        let _ = hq_db::value_items::emit_at(vault_path, &vi);
        return Ok(());
    }

    // An FYI (or a reply with no draft or message id) needs nothing more: the caller has
    // already written the event note.
    Ok(())
}

/// What the owner reads in the inbox for an email that needs a reply: enough to decide, and the
/// draft exactly as Approve sends it.
fn reply_needed_body(from: &str, subject: &str, summary: &str, draft: &str) -> String {
    format!(
        "Re: {subject}\n\n{summary}\n\nDraft:\n---\n{draft}\n---\nApprove sends this to {from} as it is. Decline drops it. To change it, decline and tell HQ what to say."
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

    /// The owner reads and answers a reply-needed email in the inbox: the item carries the draft,
    /// and its key finds the reply that Approve sends.
    #[tokio::test]
    async fn a_reply_needed_email_waits_in_the_inbox_with_its_draft() {
        let tmp = TempDir::new().unwrap();
        std::fs::create_dir_all(tmp.path().join("_data")).unwrap();
        let msg = ev_with_meta(&[
            ("from", "Amina <amina@example.com>"),
            ("subject", "Invoice 42"),
            ("messageId", "m-42"),
        ]);
        let llm = "CLASSIFICATION: needs-reply\nSUMMARY: Asks when invoice 42 will be paid.\n\
                   DRAFT: Hi Amina, it goes out on Friday.";

        handle(tmp.path(), &msg, llm).await.unwrap();

        let db = hq_db::Database::open(&tmp.path().join("_data").join("vault.db")).unwrap();
        let items =
            hq_db::value_items::list_by_state(&db, hq_core::types::ValueState::Pending).unwrap();
        assert_eq!(items.len(), 1, "{items:?}");
        let item = &items[0];
        assert_eq!(item.title, "Reply needed: Amina <amina@example.com>");
        assert!(item.body.contains("Re: Invoice 42"), "{}", item.body);
        assert!(item.body.contains("it goes out on Friday"), "{}", item.body);
        assert!(item.body.contains("Approve sends this"), "{}", item.body);
        let key = item.dedup_key.as_deref().unwrap();
        let kept = email_reply::take(tmp.path(), key).unwrap().unwrap();
        assert_eq!(kept.draft, "Hi Amina, it goes out on Friday.");
        assert!(
            mailbox::peek_messages(tmp.path(), "relay")
                .unwrap_or_default()
                .is_empty()
        );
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
