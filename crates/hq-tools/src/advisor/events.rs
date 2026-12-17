//! Telling the surfaces that an advisor call started and ended.
//!
//! A tool only returns a result, so the session scopes each tool call with [`observed`] and the
//! events `hq_advise` sends inside it reach the session's subscribers while the call runs.

use std::future::Future;
use std::time::Instant;

use hq_core::redact::redact_secrets;
use hq_core::types::SessionEvent;
use serde_json::Value;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

use crate::tasks::verify::reviewer::family_of;

struct Call {
    id: String,
    tx: UnboundedSender<SessionEvent>,
}

tokio::task_local! {
    static CALL: Call;
}

/// Runs the tool call `call_id`, handing its advisor events to `emit` as they happen.
pub async fn observed<T>(
    call_id: &str,
    emit: impl Fn(SessionEvent),
    call: impl Future<Output = T>,
) -> T {
    let (tx, mut rx) = unbounded_channel();
    let scoped = CALL.scope(
        Call {
            id: call_id.to_string(),
            tx,
        },
        call,
    );
    tokio::pin!(scoped);
    let out = loop {
        tokio::select! {
            biased;
            Some(event) = rx.recv() => emit(event),
            out = &mut scoped => break out,
        }
    };
    while let Ok(event) = rx.try_recv() {
        emit(event);
    }
    out
}

/// One call's pair of events. Dropping it unfinished (a deadline, a stop) still sends the end.
pub(super) struct Report {
    call: Option<(String, UnboundedSender<SessionEvent>)>,
    lens: &'static str,
    advisor: String,
    began: Instant,
    started: bool,
    ended: bool,
}

impl Report {
    pub(super) fn new(lens: &'static str) -> Self {
        Self {
            call: CALL.try_with(|c| (c.id.clone(), c.tx.clone())).ok(),
            lens,
            advisor: String::new(),
            began: Instant::now(),
            started: false,
            ended: false,
        }
    }

    /// Sends the start, once. `advisor` is the model about to be asked, empty when none is.
    pub(super) fn start(&mut self, advisor: &str) {
        if self.started {
            return;
        }
        self.started = true;
        self.advisor = advisor.to_string();
        let Some((call_id, tx)) = &self.call else {
            return;
        };
        let _ = tx.send(SessionEvent::AdvisorStart {
            call_id: call_id.clone(),
            advisor: self.advisor.clone(),
            family: family(&self.advisor),
            lens: self.lens.to_string(),
        });
    }

    /// Sends the end for what the tool returned.
    pub(super) fn finish(mut self, result: &anyhow::Result<Value>) {
        match result {
            Ok(out) => {
                let text = |key: &str| out.get(key).and_then(Value::as_str);
                if let Some(model) = text("advisor_model") {
                    self.start(model);
                    self.advisor = model.to_string();
                }
                let verdict = text("verdict")
                    .or_else(|| text("status"))
                    .unwrap_or("error");
                let headline = text("headline").or_else(|| text("reason")).unwrap_or("");
                self.end(
                    verdict,
                    headline,
                    strings(out, "points"),
                    strings(out, "blind_spots"),
                );
            }
            Err(e) => self.end("error", &redact_secrets(&e.to_string()), vec![], vec![]),
        }
    }

    fn end(&mut self, verdict: &str, headline: &str, points: Vec<String>, blind: Vec<String>) {
        self.start("");
        self.ended = true;
        let Some((call_id, tx)) = &self.call else {
            return;
        };
        let _ = tx.send(SessionEvent::AdvisorEnd {
            call_id: call_id.clone(),
            advisor: self.advisor.clone(),
            family: family(&self.advisor),
            lens: self.lens.to_string(),
            verdict: verdict.to_string(),
            headline: headline.to_string(),
            points,
            blind_spots: blind,
            duration_ms: self.began.elapsed().as_millis() as u64,
        });
    }
}

impl Drop for Report {
    fn drop(&mut self) {
        if self.started && !self.ended {
            self.end(
                "cancelled",
                "The advisor call was stopped before it answered.",
                vec![],
                vec![],
            );
        }
    }
}

fn family(model: &str) -> String {
    if model.is_empty() {
        String::new()
    } else {
        family_of(model).to_string()
    }
}

fn strings(out: &Value, key: &str) -> Vec<String> {
    out.get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect()
}
