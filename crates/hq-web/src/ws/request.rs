//! The chat message a client sent, as the handler sees it, and what is kept about it when saved.

use crate::chat_uploads::{self, ChatAttachment, ResolvedAttachment};
use serde_json::json;

/// One chat message as the browser sent it, after its files were resolved.
pub(super) struct ChatRequest {
    pub(super) text: String,
    pub(super) thread_id: Option<String>,
    pub(super) files: Vec<ResolvedAttachment>,
    pub(super) client_id: Option<String>,
    pub(super) replace_from: Option<String>,
    /// `Some(VOICE_SOURCE)` for a question asked by voice.
    pub(super) source: Option<&'static str>,
    /// What the phone reported with this message; dropped after the turn starts.
    pub(super) device: Option<crate::device_actions_api::DeviceInfo>,
    /// Which app wrote it; see [`app_via`].
    pub(super) via: &'static str,
    /// The message it answers, if the owner swiped one.
    pub(super) reply_to: Option<String>,
    /// Sent off the record.
    pub(super) off_record: bool,
    /// Where it was sent from, when it was sent from inside a topic.
    pub(super) topic: crate::topic_send::TopicSend,
    /// Text the phone read off the screen under the voice sheet, for this one question.
    pub(super) screen: Option<ScreenShare>,
}

/// The `screen` object of a chat frame, as the phone sent it.
#[derive(serde::Deserialize)]
pub(super) struct ScreenFrame {
    /// The app's name as the phone shows it.
    pub(super) app: Option<String>,
    pub(super) text: Option<String>,
}

/// The most characters of screen text a question carries.
pub(super) const MAX_SCREEN_CHARS: usize = 4_000;
const MAX_APP_CHARS: usize = 60;

/// Words an app drew on the screen, shared by the owner for one question. Another person's words
/// (a web page, a message, a comment), so the model reads them inside the untrusted-source block and
/// the turn starts tainted, as after a web fetch. They are never saved with the message.
pub(super) struct ScreenShare {
    app: String,
    text: String,
}

impl ScreenShare {
    /// What the phone sent, cleaned: a one-line app name, text without control characters and cut to
    /// [`MAX_SCREEN_CHARS`]. `None` when there is no text.
    pub(super) fn from_frame(frame: Option<ScreenFrame>) -> Option<Self> {
        let frame = frame?;
        let text: String = frame
            .text?
            .chars()
            .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
            .take(MAX_SCREEN_CHARS)
            .collect();
        let text = text.trim().to_string();
        if text.is_empty() {
            return None;
        }
        let app: String = frame
            .app
            .unwrap_or_default()
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(MAX_APP_CHARS)
            .collect();
        let app = if app.is_empty() {
            "another app".to_string()
        } else {
            app
        };
        Some(Self { app, text })
    }

    /// Why the turn is tainted, as the denial message names it.
    pub(super) fn taint_source(&self) -> String {
        "screen text".to_string()
    }

    /// The message the model reads: the owner's words, then the screen text in an untrusted block.
    pub(super) fn append_to(&self, message: &str) -> String {
        let label = format!("on-screen text from {}", self.app);
        format!(
            "{message}\n\n{}",
            hq_agent::context::trust::wrap_untrusted(&label, &self.text)
        )
    }
}

/// The apps that talk to the chat socket. Anything else, or nothing, is the web app.
pub(super) fn app_via(raw: Option<&str>) -> &'static str {
    match raw {
        Some("android") => "android",
        Some("desktop") => "desktop",
        _ => "web",
    }
}

/// The one source a chat message may carry: it marks a spoken question in every app (D7).
pub(crate) const VOICE_SOURCE: &str = "voice";

pub(super) fn spoken_source(raw: Option<&str>) -> Option<&'static str> {
    (raw == Some(VOICE_SOURCE)).then_some(VOICE_SOURCE)
}

/// What HQ keeps about a user message beyond its text: where it came from and the sender's id, so a
/// watcher that missed `turn_start` still finds its thread. `None` when there is nothing to keep.
pub(super) fn user_meta(req: &ChatRequest) -> Option<serde_json::Value> {
    let mut meta = serde_json::Map::new();
    if let Some(source) = req.source {
        meta.insert("source".into(), json!(source));
    }
    if let Some(id) = hq_db::client_ids::usable(req.client_id.as_deref()) {
        meta.insert("client_id".into(), json!(id));
    }
    (!meta.is_empty()).then_some(serde_json::Value::Object(meta))
}

/// The person's message as it is saved: without the ephemeral `<hq-context>` block (the model
/// still gets it), with the attachment marker.
pub(super) fn stored_text(req: &ChatRequest) -> String {
    let user_clean = hq_agent::threads::strip_hq_context(&req.text);
    let metas: Vec<ChatAttachment> = req.files.iter().map(|f| f.meta.clone()).collect();
    format!("{user_clean}{}", chat_uploads::marker(&metas))
        .trim_start()
        .to_string()
}
