//! What a running chat turn does with the session's side channels: events to the socket and the
//! record, helpers that settle, the taint stamp and progress notes.

use super::*;

impl ChatTurn {
    pub(super) fn event_sink(
        &self,
        streamed: Arc<AtomicBool>,
    ) -> Box<dyn Fn(SessionEvent) + Send + Sync + 'static> {
        let (tx, tid, record) = (self.tx.clone(), self.tid.clone(), self.record.clone());
        let db = self.db.clone();
        let sent = std::sync::atomic::AtomicUsize::new(0);
        Box::new(move |event| {
            let is_text = matches!(event, SessionEvent::TextDelta(_));
            let event = {
                let mut record = record.lock().unwrap_or_else(|e| e.into_inner());
                record.observe(&event);
                if is_text {
                    streamed.store(true, Ordering::Relaxed);
                    // A closing `Quick replies:` line becomes buttons, so no screen gets it as text.
                    let fresh = record.unsent(sent.load(Ordering::Relaxed)).to_string();
                    sent.fetch_add(fresh.len(), Ordering::Relaxed);
                    SessionEvent::TextDelta(fresh)
                } else {
                    event
                }
            };
            if matches!(&event, SessionEvent::TextDelta(t) if t.is_empty()) {
                return;
            }
            if let SessionEvent::Steered { text } = &event {
                steer::applied(&record, text);
            }
            // A delegation names its runs: the step carries them structured, and each gets its
            // own start (and end, when it already settled) so the client need not read text.
            let runs = match &event {
                SessionEvent::ToolEnd {
                    tool_name, result, ..
                } if tool_name == helpers::SPAWN_TOOL => helpers::runs_in_result(&db, result),
                _ => Vec::new(),
            };
            if let Some(msg) = session_event_json(&event, &tid, &runs) {
                let _ = tx.send(msg);
            }
            if let SessionEvent::ToolEnd {
                tool_name, result, ..
            } = &event
                && let Some(frame) = crate::topic_send::sync_after_tool(
                    &db,
                    tid.as_deref().unwrap_or_default(),
                    tool_name,
                    result,
                )
            {
                let _ = tx.send(frame);
            }
            for msg in helpers::start_messages(&tid, &runs) {
                let _ = tx.send(msg);
            }
        })
    }

    /// A background child settled. With automatic follow-up on, the follow-up
    /// turn speaks for it; otherwise a plain notice lands in the chat so the
    /// result is not lost. The notice never claims HQ will act on it.
    pub(super) fn child_sink(&self) -> hq_agent::agents::CompletionSink {
        let (db, tx, tid) = (self.db.clone(), self.tx.clone(), self.tid.clone());
        Arc::new(move |event| {
            // The socket hears every settled child, follow-up or not.
            if let Some(msg) = event
                .run_id
                .as_deref()
                .and_then(|id| helpers::settled_message(&db, &tid, id))
            {
                let _ = tx.send(msg);
            }
            let followup_on = hq_core::config::HqConfig::load_cached()
                .map(|c| c.collaboration.supervision_followup)
                .unwrap_or(true);
            let Some(thread) = tid.as_deref().filter(|_| !followup_on) else {
                return;
            };
            let state = if event.success {
                "finished"
            } else {
                "did not finish cleanly"
            };
            let content = format!(
                "A helper {state}: {} ({}). I have not looked at its work yet. Ask me to go through it.",
                event.task_id, event.role
            );
            let saved = db.with_conn(|c| {
                hq_db::chat::add_message_with_meta(
                    c,
                    thread,
                    "assistant",
                    &content,
                    Some(&json!({"subagent_notice": event.run_id})),
                )
            });
            match saved {
                Ok(m) => {
                    let _ = tx.send(
                        TurnEnd {
                            thread_id: Some(thread.to_string()),
                            message_id: Some(m.message_id),
                            for_owner: Some(false),
                            ..Default::default()
                        }
                        .wire(),
                    );
                }
                Err(e) => tracing::warn!(thread, "could not save sub-agent notice: {e}"),
            }
        })
    }

    /// Stamps this turn's reply with the source that first tainted the turn, so a later turn
    /// that has the reply in view starts tainted (`hq_agent::fold::view_taint`).
    pub(super) fn taint_sink(&self) -> hq_agent::governance::TaintSink {
        let record = self.record.clone();
        Arc::new(move |source| {
            record
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .set_taint(source);
        })
    }

    /// Notes what this reply's own turn read, so only such a reply keeps the chat careful.
    pub(super) fn read_sink(&self) -> hq_agent::governance::TaintSink {
        let record = self.record.clone();
        Arc::new(move |source| {
            record
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .set_read(source);
        })
    }

    /// report_progress notes stream into the reply bubble; web has no
    /// background_turns row, so there is nothing else to update.
    pub(super) fn progress_sink(&self) -> hq_agent::native_hq::ProgressSink {
        let (tx, tid) = (self.tx.clone(), self.tid.clone());
        Arc::new(move |event| {
            if event.note.is_none() {
                return;
            }
            let note = hq_agent::native_hq::render_progress_note("", &event);
            let content = format!("\n\n> {note}\n\n");
            let _ = tx.send(
                TextDelta {
                    thread_id: tid.clone(),
                    content,
                    thinking: false,
                }
                .wire(),
            );
        })
    }
}
