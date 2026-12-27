//! ingest-event processing worker — the "agents reason about events" layer.
//!
//! Works through the `agent-worker` mailbox on its own loop, one message at a time. For each event it:
//!   1. gate-filters (drops learned noise BEFORE spending any tokens),
//!   2. reasons about it via the LLM router (terse triage),
//!   3. writes a result note to `.vault/_events/<date>/`.
//!
//! An email that needs a reply also becomes an inbox item (`email_triage`).

use crate::notif_gate::{GateDecision, gate_decision, parse_event_header};
use chrono::Utc;
use hq_core::mailbox;
use hq_core::types::{ChatMessage, MailboxMessage, MessageRole};
use hq_llm::{LlmProvider, provider::ChatRequest, router::LlmRouter};
use std::path::{Path, PathBuf};
use tracing::{info, warn};

const WORKER_MAILBOX: &str = "agent-worker";
const REASON_TIMEOUT_SECS: u64 = 60;
/// The longest the dedicated worker loop goes without draining the mailbox. A message delivered
/// by this process wakes it at once (`hq_core::mailbox::arrivals`); this is the net for one
/// another process wrote. It used to look every 20 s.
const WORKER_LOOP_INTERVAL_SECS: u64 = 300;

/// Dedicated background loop for event reasoning. Spawned once at daemon start
/// so it runs independently of the sequential task scheduler, and slow tasks
/// (memory consolidation, embeddings) can never delay inbound events.
pub async fn run_agent_worker_loop(vault_path: PathBuf) {
    info!(
        interval_secs = WORKER_LOOP_INTERVAL_SECS,
        "agent-worker: dedicated reasoning loop started"
    );
    // What the last run was working on when it stopped.
    match mailbox::put_back_unfinished(&vault_path, WORKER_MAILBOX) {
        Ok(0) => {}
        Ok(n) => info!(
            events = n,
            "agent-worker: picking up events a restart cut short"
        ),
        Err(e) => warn!(error = %e, "agent-worker: could not pick up unfinished events"),
    }
    loop {
        // Armed before the drain, so a message that arrives during it wakes the next wait.
        let arrived = hq_core::mailbox::arrivals().notified();
        tokio::pin!(arrived);
        arrived.as_mut().enable();
        match run_agent_worker_cycle(&vault_path).await {
            Ok(n) if n > 0 => info!(processed = n, "agent-worker: reasoned events"),
            Ok(_) => {}
            Err(e) => warn!(error = %e, "agent-worker: cycle failed"),
        }
        let net = std::time::Duration::from_secs(WORKER_LOOP_INTERVAL_SECS);
        let _ = tokio::time::timeout(net, arrived).await;
    }
}

/// Drain and process the worker mailbox. Returns the number of events reasoned
/// about (drops are skipped without spending tokens and don't count).
pub async fn run_agent_worker_cycle(vault_path: &Path) -> anyhow::Result<usize> {
    let mut waiting = mailbox::take_each(vault_path, WORKER_MAILBOX)?.peekable();
    if waiting.peek().is_none() {
        return Ok(0);
    }
    let router = LlmRouter::from_env_unattended();
    let mut processed = 0;
    for taken in waiting {
        let from = taken.message.from.clone();
        match process_event(vault_path, &router, &taken.message).await {
            Ok(true) => {
                processed += 1;
                taken.done();
            }
            Ok(false) => {
                info!(%from, "agent-worker: event gated as noise, skipped");
                taken.done();
            }
            Err(e) => {
                // A transient failure (disk, relay) is tried again instead of losing the event.
                taken.put_back();
                warn!(error = %e, %from, "agent-worker: processing failed, tried again later");
            }
        }
    }
    Ok(processed)
}

/// Returns `Ok(true)` if the event was reasoned about and emitted,
/// `Ok(false)` if it was gated as noise (no reasoning, no notification).
async fn process_event(
    vault_path: &Path,
    router: &LlmRouter,
    msg: &MailboxMessage,
) -> anyhow::Result<bool> {
    // Drop learned noise before spending any tokens.
    if gate_decision(vault_path, msg) == GateDecision::Drop {
        return Ok(false);
    }

    // Mail about money (marked on this device by the ingest) is kept as its sender and subject
    // and never put to a model.
    if msg.meta.contains_key("finance") {
        write_event_note(vault_path, msg, "Mail about money. No model read it.")?;
        return Ok(true);
    }

    if crate::email_triage::is_email_triage(msg) {
        // The ingest layer only forwards raw email fields; the structured
        // CLASSIFICATION/SUMMARY/DRAFT prompt is built here and must reach the
        // model verbatim, or parse_triage finds no sections.
        let identity = hq_core::config::HqConfig::load_cached()
            .ok()
            .and_then(|cfg| {
                let company_id = msg.meta.get("company_id").map(String::as_str).unwrap_or("");
                let co = if company_id.is_empty() {
                    cfg.default_company_config().cloned()
                } else {
                    cfg.company_by_id(company_id).cloned()
                }?;
                Some((co.identity.contact_name, co.identity.role, co.name))
            });
        let identity_ref = identity
            .as_ref()
            .map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str()));
        let prompt = crate::email_triage::build_prompt(msg, identity_ref);
        let drafted = complete(router, "fast", prompt).await.unwrap_or_default();
        shadow_email(vault_path, msg, &drafted);
        write_event_note(vault_path, msg, &drafted)?;
        crate::email_triage::handle(vault_path, msg, &drafted).await?;
        return Ok(true);
    }

    let reasoned = reason_about(router, &msg.content).await;
    if let Some(summary) = &reasoned {
        shadow_event(vault_path, msg, summary);
    }
    let summary = reasoned.unwrap_or_else(|| body_after_header(&msg.content).to_string());

    write_event_note(vault_path, msg, &summary)?;
    Ok(true)
}

/// The event's own first lines: what a rule with no model would say, which the tiny shadow head
/// is scored against the model's summary with.
fn first_lines(content: &str) -> String {
    body_after_header(content)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(2)
        .collect::<Vec<_>>()
        .join(" ")
}

/// The database the tiny shadow heads write to, when this vault has one.
fn shadow_db(vault_path: &Path) -> Option<hq_db::Database> {
    let path = vault_path.join("_data").join("vault.db");
    path.is_file()
        .then(|| hq_db::Database::open(&path).ok())
        .flatten()
}

/// Shadow only: scores a tiny head on the model's CLASSIFICATION of this email.
fn shadow_email(vault_path: &Path, msg: &MailboxMessage, model_output: &str) {
    if model_output.trim().is_empty() {
        return;
    }
    let Some(db) = shadow_db(vault_path) else {
        return;
    };
    let meta = |k: &str| msg.meta.get(k).map(String::as_str).unwrap_or("");
    let text = format!(
        "{}\n{}",
        meta("subject"),
        if meta("snippet").is_empty() {
            meta("body")
        } else {
            meta("snippet")
        }
    );
    let label = if crate::email_triage::parse_triage(model_output).needs_reply {
        "needs-reply"
    } else {
        "fyi"
    };
    hq_memory::tiny::label(&db, &hq_memory::tiny::site::EMAIL_TRIAGE, &text, label);
}

/// Shadow only: scores the event's own first lines against the model's summary.
fn shadow_event(vault_path: &Path, msg: &MailboxMessage, summary: &str) {
    let Some(db) = shadow_db(vault_path) else {
        return;
    };
    hq_memory::tiny::text(
        &db,
        &hq_memory::tiny::site::EVENT_TRIAGE,
        &msg.content,
        &first_lines(&msg.content),
        summary,
    );
}

async fn reason_about(router: &LlmRouter, content: &str) -> Option<String> {
    let content = hq_agent::context::trust::wrap_untrusted("an external event", content);
    let prompt = format!(
        "You are HQ's event triage. An external event arrived:\n\n{content}\n\n\
         In 2-3 short lines: what happened, why it might matter, and any action worth taking. \
         Be terse. No preamble, no restating the event verbatim."
    );
    complete(router, "fast", prompt).await
}

async fn complete(router: &LlmRouter, model: &str, prompt: String) -> Option<String> {
    let request = ChatRequest {
        model: model.to_string(),
        messages: vec![ChatMessage {
            image_parts: Vec::new(),
            role: MessageRole::User,
            content: prompt,
            tool_calls: vec![],
            tool_call_id: None,
            reasoning_content: None,
        }],
        ..Default::default()
    };
    match tokio::time::timeout(
        std::time::Duration::from_secs(REASON_TIMEOUT_SECS),
        hq_llm::with_origin(hq_llm::origin::BACKGROUND, router.chat(&request)),
    )
    .await
    {
        Ok(Ok(r)) => Some(r.message.content.trim().to_string()),
        Ok(Err(e)) => {
            warn!(error = %e, "agent-worker: LLM call failed, forwarding raw body");
            None
        }
        Err(_) => {
            warn!("agent-worker: LLM timed out, forwarding raw body");
            None
        }
    }
}

/// Event body with the leading header line (and its blank line) stripped.
fn body_after_header(content: &str) -> &str {
    match content.split_once("\n\n") {
        Some((first, rest)) if first.trim_start().starts_with('[') => rest,
        _ => content,
    }
}

fn write_event_note(vault_path: &Path, msg: &MailboxMessage, summary: &str) -> anyhow::Result<()> {
    let (source, kind) = parse_event_header(&msg.content)
        .map(|h| (h.source, h.kind))
        .unwrap_or_else(|| ("event".to_string(), "event".to_string()));
    let now = Utc::now();
    let dir = vault_path
        .join("_events")
        .join(now.format("%Y-%m-%d").to_string());
    std::fs::create_dir_all(&dir)?;
    // Include a short msg-id fragment so two events with the same source/kind in
    // the same second don't collide and silently overwrite each other.
    let id_frag = msg.id.get(..8).unwrap_or(&msg.id);
    let fname = format!(
        "{}-{}-{}-{}.md",
        source,
        kind.replace('.', "_"),
        now.timestamp(),
        id_frag
    );
    let note = format!(
        "---\nsource: {source}\nkind: {kind}\nts: {}\n---\n\n# {source} / {kind}\n\n{summary}\n\n## Raw event\n\n```\n{}\n```\n",
        now.to_rfc3339(),
        msg.content
    );
    std::fs::write(dir.join(&fname), &note)?;
    record_event_provenance(
        vault_path,
        &format!("_events/{}/{fname}", now.format("%Y-%m-%d")),
        &note,
    );
    Ok(())
}

/// An event's words come from outside (a mail, a webhook, a notice), so its note is recorded as
/// imported: never the owner's words, and no longer of unknown origin.
fn record_event_provenance(vault_path: &Path, rel: &str, note: &str) {
    let Some(db) = shadow_db(vault_path) else {
        return;
    };
    let writer = hq_db::provenance::Attribution {
        actor_id: Some("system:agent-worker"),
        source_kind: Some(hq_db::provenance::SourceKind::Imported),
        session_id: None,
        task_id: None,
    };
    let hash = hq_db::search::content_hash(note);
    if let Err(e) = db.with_conn(|c| hq_db::provenance::record(c, rel, &hash, &writer)) {
        warn!(path = rel, error = %e, "agent-worker: could not record the event note's origin");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::user_model::{UserModel, UserTrait, save_user_model};
    use hq_core::types::MailboxMessageType;
    use serde_json::json;
    use tempfile::TempDir;

    fn ev(content: &str) -> MailboxMessage {
        mailbox::new_message(
            "ingest",
            "agent-worker",
            MailboxMessageType::Direct,
            None,
            content,
            None,
        )
    }

    #[test]
    fn body_after_header_strips_header() {
        assert_eq!(
            body_after_header("[hq-event source=x kind=y]\n\nthe body"),
            "the body"
        );
        assert_eq!(body_after_header("plain body"), "plain body");
    }

    #[tokio::test]
    async fn an_event_note_is_recorded_as_imported_and_money_mail_skips_the_model() {
        let tmp = TempDir::new().unwrap();
        std::fs::create_dir_all(tmp.path().join("_data")).unwrap();
        let db = hq_db::Database::open(&tmp.path().join("_data").join("vault.db")).unwrap();
        let mut msg = ev("[mail-ingest flow=email-triage source=gmail kind=email.totriage]\n\nx");
        msg.meta.insert("finance".into(), "1".into());
        // A router with no provider: a finance event never reaches it.
        assert!(
            process_event(tmp.path(), &LlmRouter::from_env(), &msg)
                .await
                .unwrap()
        );

        let day = Utc::now().format("%Y-%m-%d").to_string();
        let file = std::fs::read_dir(tmp.path().join("_events").join(&day))
            .unwrap()
            .next()
            .unwrap()
            .unwrap();
        let rel = format!("_events/{day}/{}", file.file_name().to_string_lossy());
        let note = std::fs::read_to_string(file.path()).unwrap();
        assert!(note.contains("No model read it"));
        let hash = hq_db::search::content_hash(&note);
        let kept = db
            .with_conn(|c| hq_db::provenance::current(c, &rel, &hash))
            .unwrap()
            .expect("recorded");
        assert_eq!(kept.source_kind, hq_db::provenance::SourceKind::Imported);
    }

    #[test]
    fn write_event_note_creates_dated_file() {
        let tmp = TempDir::new().unwrap();
        let msg = ev("[hq-event flow=ci source=github kind=ci.failed]\n\nmain red");
        write_event_note(tmp.path(), &msg, "CI failed on main.").unwrap();
        let day = Utc::now().format("%Y-%m-%d").to_string();
        let dir = tmp.path().join("_events").join(&day);
        let files: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .collect();
        assert_eq!(files.len(), 1);
        let content = std::fs::read_to_string(files[0].path()).unwrap();
        assert!(content.contains("source: github"));
        assert!(content.contains("CI failed on main."));
        assert!(content.contains("kind: ci.failed"));
    }

    #[tokio::test]
    async fn noise_event_is_dropped_without_reasoning() {
        let tmp = TempDir::new().unwrap();
        let mut m = UserModel::default();
        m.merge(
            "notif.github.dependabot",
            UserTrait {
                value: json!("noise"),
                confidence: 0.9,
                last_updated: Some(Utc::now()),
            },
        );
        save_user_model(tmp.path(), &m).unwrap();
        let router = LlmRouter::from_env();
        let msg = ev("[hq-event flow=gh source=github kind=dependabot]\n\nbump dep");
        // gate says Drop → returns false, no _events note
        let reasoned = process_event(tmp.path(), &router, &msg).await.unwrap();
        assert!(!reasoned);
        assert!(!tmp.path().join("_events").exists());
        assert_eq!(mailbox::message_count(tmp.path(), "relay").unwrap_or(0), 0);
    }
}
