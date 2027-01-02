//! Jobs HQ splits off its own reply (`split_work`, `docs/WORK_STREAMS.md`). Each is a work stream
//! whose line in the main chat HQ wrote, and whose instructions are HQ's words, not the owner's.
//! When the last of a split ends and something was to come after, the main chat gets one more
//! turn to put the results together.

use super::{
    ChatTurn, ChatTurnSlot, DriverStart, SharedRecord, TurnRecord, journal, load_config,
    spawn_supervised, start_driver_turn_if, steer, thread_history_before,
};
use crate::WsState;
use async_trait::async_trait;
use hq_core::frames::{StreamUpdate, TurnStart};
use hq_db::streams::{self, Joined};
use hq_tools::split_work::{JobStarter, Part, Split};
use serde_json::{Map, Value, json};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

/// How often a finished split looks for the main chat to be free, and for how long.
const RETRY: Duration = Duration::from_secs(3);
const TRIES: u32 = 600;

/// Each time the owner pressed Stop on a reply that was running. A split waiting for the main chat
/// to be free is dropped then, so no reply starts right after a Stop.
static STOPS: AtomicU64 = AtomicU64::new(0);

pub(super) fn owner_stopped() {
    STOPS.fetch_add(1, Ordering::SeqCst);
}

/// The seam `split_work` uses to reach this server's chat.
pub(crate) struct WebJobStarter {
    state: Weak<WsState>,
}

impl WebJobStarter {
    pub(crate) fn new(state: &Arc<WsState>) -> Self {
        Self {
            state: Arc::downgrade(state),
        }
    }
}

#[async_trait]
impl JobStarter for WebJobStarter {
    async fn start(&self, main_thread: &str, split: Split) -> Result<(), String> {
        let state = self
            .state
            .upgrade()
            .ok_or("the HQ web server is shutting down")?;
        start(&state, main_thread, split).await
    }
}

/// Starts every part of `split` beside the reply running in `main`, or none of them.
pub(super) async fn start(state: &Arc<WsState>, main: &str, split: Split) -> Result<(), String> {
    let mut turns = state.active_chat_turns.write().await;
    let off_record = turns
        .get(main)
        .ok_or("jobs are split off a reply that is running in the main chat")?
        .record
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_off_record();
    if off_record {
        return Err(
            "the owner's message is off the record, so nothing of it may be carried into another job"
                .into(),
        );
    }
    let any = streams::MAX_RUNNING - super::stream::replying(&state.db, &turns);
    let free = state
        .db
        .with_conn(|c| {
            let split = streams::MAX_SPLIT - streams::split_running_count(c)?;
            Ok(any.min(split).max(0))
        })
        .map_err(|e| {
            tracing::warn!("split_work: could not count the jobs running: {e:#}");
            "HQ could not look at the jobs already running"
        })?;
    if split.parts.len() as i64 > free {
        return Err(format!(
            "only {free} more can run beside this now: give that many parts, or do the work here"
        ));
    }
    let config =
        load_config(state, &Some(main.to_string())).ok_or("HQ's config could not be read")?;
    let note = streams::split_note(
        &uuid::Uuid::new_v4().to_string(),
        split.then.as_deref(),
        split.taint.as_deref(),
    );
    for part in &split.parts {
        start_part(
            state,
            &mut turns,
            config.clone(),
            main,
            part,
            &note,
            &split.taint,
        )
        .map_err(|e| {
            tracing::warn!("split_work: a part did not start: {e:#}");
            format!("\"{}\" could not be started: do it here", part.title)
        })?;
    }
    Ok(())
}

fn start_part(
    state: &Arc<WsState>,
    turns: &mut std::collections::HashMap<String, ChatTurnSlot>,
    config: Arc<hq_core::config::HqConfig>,
    main: &str,
    part: &Part,
    note: &Value,
    taint: &Option<String>,
) -> anyhow::Result<()> {
    let prompt = format!("{}\n{}", hq_agent::fold::streams::PART_OPEN, part.prompt);
    let (thread_id, line) = state.db.with_conn(|c| {
        let tx = hq_db::write_tx::immediate(c)?;
        let thread_id = streams::create_chat(&tx, &part.title)?;
        let mut meta = Map::new();
        meta.insert(
            streams::META_KEY.into(),
            streams::started_mark(&thread_id, &part.title),
        );
        meta.insert(streams::SPLIT_KEY.into(), note.clone());
        let line = hq_db::chat::add_message_with_meta(
            &tx,
            main,
            "assistant",
            &format!("Split off to run beside this: {}", part.title),
            Some(&Value::Object(meta)),
        )?;
        streams::add(
            &tx,
            &thread_id,
            main,
            &line.message_id,
            &part.title,
            &chrono::Utc::now().to_rfc3339(),
        )?;
        let line = hq_db::chat::get_stored(&tx, main, &line.message_id)?
            .ok_or_else(|| anyhow::anyhow!("the job's line was not saved"))?;
        tx.commit()?;
        Ok((thread_id, line))
    })?;
    // Read before the instructions are saved: a turn's history ends before its own message.
    let history = thread_history_before(&state.db, &thread_id, &config.context_fold, false);
    let meta = json!({"source": {"kind": "hq", "from": "main"}});
    let message = state.db.with_conn(|c| {
        hq_db::chat::add_message_with_meta(c, &thread_id, "user", &prompt, Some(&meta))
    })?;
    state.broadcast(
        &StreamUpdate {
            thread_id: Some(main.to_string()),
            stream_thread_id: thread_id.clone(),
            message_id: line.message.message_id.clone(),
            title: part.title.clone(),
            status: streams::RUNNING.into(),
            reply: json!(line),
            ..Default::default()
        }
        .wire(),
    );
    let message_id = message.message_id.clone();
    let saved = hq_db::chat::StoredMessage {
        message,
        meta: Some(meta),
        recorded_via: None,
        marks: Default::default(),
    };
    state.broadcast(
        &TurnStart {
            thread_id: Some(thread_id.clone()),
            user_message: json!(saved),
            ..Default::default()
        }
        .wire(),
    );

    let record: SharedRecord = Arc::new(std::sync::Mutex::new(TurnRecord::dispatched()));
    {
        let mut r = record.lock().unwrap_or_else(|e| e.into_inner());
        r.set_vault(state.vault_path.clone());
        r.set_screen_taint(taint.clone());
        r.set_user_message(Some(message_id));
    }
    steer::bind(&record, state);
    journal::keep(state, &thread_id, &record);
    let turn = ChatTurn {
        db: state.db.clone(),
        tx: state.tx.clone(),
        turns: state.active_chat_turns.clone(),
        tid: Some(thread_id.clone()),
        record: record.clone(),
        ask: None,
        spoken: None,
        offer: None,
        device: None,
        secret_requests: state.secret_requests.clone(),
    };
    let abort = spawn_supervised(turn, config, prompt, history, Vec::new());
    turns.insert(
        thread_id,
        ChatTurnSlot {
            abort,
            record,
            ask_id: None,
        },
    );
    Ok(())
}

/// What the main chat is asked once every part of a split has ended.
fn join_prompt(joined: &Joined) -> String {
    let parts: Vec<String> = joined
        .parts
        .iter()
        .map(|(title, status)| format!("\"{title}\" ({status})"))
        .collect();
    format!(
        "[HQ: every job you split off has ended: {}. Their answers are above in this chat. Check \
         them before relying on them, say what is missing, and do what you planned next.]\n{}",
        parts.join(", "),
        joined.then
    )
}

/// Gives the main chat its turn to put a split together, once no reply is running there.
pub(super) fn join(state: Arc<WsState>, home: String, joined: Joined) {
    let stops = STOPS.load(Ordering::SeqCst);
    tokio::spawn(async move {
        let mut driver = json!({"mode": "split_join", "tell": true});
        if let Some(taint) = &joined.taint {
            driver["untrusted_source"] = json!(taint);
        }
        let prompt = join_prompt(&joined);
        for _ in 0..TRIES {
            let started = start_driver_turn_if(
                &state,
                &home,
                prompt.clone(),
                driver.clone(),
                Box::new(move || STOPS.load(Ordering::SeqCst) == stops),
            )
            .await;
            if started != DriverStart::Busy && started != DriverStart::NoConfig {
                return;
            }
            tokio::time::sleep(RETRY).await;
        }
        tracing::warn!("a split's results were not put together: the main chat stayed busy");
    });
}
