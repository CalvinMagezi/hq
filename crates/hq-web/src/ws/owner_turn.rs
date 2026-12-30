//! Starts the reply to a message the owner sent, once it is saved.

use super::request::{self, ChatRequest, stored_text};
use super::thread::ThreadHistory;
use super::{
    ChatTurn, ChatTurnSlot, SharedRecord, TurnRecord, journal, load_config, spawn_supervised,
    steer, with_quote,
};
use crate::WsState;
use std::collections::HashMap;
use std::sync::Arc;

/// What saving the owner's message gave back.
pub(super) struct Opened {
    /// The chat that answers.
    pub(super) tid: Option<String>,
    /// The chat the message it replies to is in. A work stream answers a message of the main chat.
    pub(super) quote_in: Option<String>,
    pub(super) history: ThreadHistory,
    pub(super) topic: Option<String>,
    /// The saved copy of the message in the answering chat.
    pub(super) user_message: Option<String>,
}

/// Spawns the reply and takes the chat's slot. The caller holds the turn lock.
pub(super) async fn start(
    state: &Arc<WsState>,
    turns: &mut HashMap<String, ChatTurnSlot>,
    req: ChatRequest,
    asked_at: i64,
    opened: Opened,
) {
    let Opened {
        tid,
        quote_in,
        history,
        topic,
        user_message,
    } = opened;
    let Some(config) = load_config(state, &tid) else {
        return;
    };
    let record: SharedRecord = Arc::new(std::sync::Mutex::new(TurnRecord::recorded_via(Some(
        req.via,
    ))));
    {
        let mut r = record.lock().unwrap_or_else(|e| e.into_inner());
        r.set_vault(state.vault_path.clone());
        r.set_off_record(req.off_record);
        r.set_topic(topic);
        r.set_screen_taint(
            req.screen
                .as_ref()
                .map(request::ScreenShare::taint_source)
                .or_else(|| req.shared.as_ref().map(request::SharedShare::taint_source))
                .or_else(|| req.talk.as_ref().and_then(super::TalkPart::taint_source))
                .or_else(|| (!req.files.is_empty()).then(|| request::ATTACHED_SOURCE.to_string())),
        );
        r.set_shared_files(req.shared.as_ref().map(request::SharedShare::file_label));
        r.set_user_message(user_message);
    }
    steer::bind(&record, state);
    if let Some(t) = tid.as_deref() {
        journal::keep(state, t, &record);
    }
    let message = with_quote(state, quote_in.as_deref(), &req);
    let message = match &req.screen {
        Some(screen) => screen.append_to(&message),
        None => message,
    };
    let message = match &req.shared {
        Some(shared) => shared.append_to(&message),
        None => message,
    };
    let message = match &req.talk {
        Some(talk) => talk.append_to(&message),
        None => message,
    };
    let turn = ChatTurn {
        db: state.db.clone(),
        tx: state.tx.clone(),
        turns: state.active_chat_turns.clone(),
        tid: tid.clone(),
        record: record.clone(),
        ask: None,
        spoken: req
            .source
            .map(|_| hq_agent::threads::strip_hq_context(&req.text).to_string()),
        offer: Some(crate::offers_api::OfferContext {
            asked_at,
            text: stored_text(&req),
            registry: state.registry(),
            voice: req.source.is_some()
                || hq_tools::capabilities::offers::is_voice_client_id(req.client_id.as_deref()),
        }),
        device: tid.as_deref().and_then(|t| {
            crate::device_actions_api::device_for_turn(state, t, req.device.as_ref())
        }),
        secret_requests: state.secret_requests.clone(),
    };
    let abort = spawn_supervised(turn, config, message, history, req.files);
    if let Some(t) = tid {
        turns.insert(
            t,
            ChatTurnSlot {
                abort,
                record,
                ask_id: None,
            },
        );
    }
}
