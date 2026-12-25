//! Every frame the chat socket sends, declared once. The web and phone types are generated from
//! this list (`tests/frames_generated.rs`), so a field renamed or removed here stops both apps
//! building until they follow.
//!
//! It lives here rather than in `hq-web` because the chat relays write a frame too and sit below
//! the web server.

use serde::Serialize;
use serde_json::Value;

/// What the generators read about one frame.
pub struct FrameShape {
    /// The Rust name.
    pub name: &'static str,
    /// The value of `type` on the socket.
    pub wire: &'static str,
    /// Each field's name and its Rust type as written.
    pub fields: &'static [(&'static str, &'static str)],
}

macro_rules! server_frames {
    ($(
        $(#[$doc:meta])*
        $name:ident = $wire:literal { $($(#[$field_doc:meta])* $field:ident: $ty:ty,)* }
    )*) => {
        $(
            $(#[$doc])*
            #[derive(Debug, Clone, Default, Serialize)]
            pub struct $name { $($(#[$field_doc])* pub $field: $ty,)* }

            impl $name {
                /// The frame as it goes on the socket.
                pub fn wire(self) -> String {
                    ServerFrame::from(self).wire()
                }
            }

            impl From<$name> for ServerFrame {
                fn from(frame: $name) -> Self {
                    ServerFrame::$name(frame)
                }
            }
        )*

        /// One frame of the chat socket.
        #[derive(Debug, Clone, Serialize)]
        #[serde(tag = "type")]
        pub enum ServerFrame {
            $(#[serde(rename = $wire)] $name($name),)*
        }

        /// Every frame, in the order declared.
        pub const FRAME_SHAPES: &[FrameShape] = &[$(FrameShape {
            name: stringify!($name),
            wire: $wire,
            fields: &[$((stringify!($field), stringify!($ty)),)*],
        },)*];
    };
}

server_frames! {
    /// A reply started. Carries the saved question so other tabs can show it.
    TurnStart = "turn_start" {
        thread_id: Option<String>,
        user_message: Value,
        /// Which app wrote the question.
        recorded_via: Option<String>,
        client_id: Option<String>,
        /// The message an edit or regenerate replaced, with everything after it.
        replace_from: Option<String>,
        source: Option<String>,
        topic: Option<String>,
        /// The topic whose own chat this is: `id`, `tag` and `name`.
        topic_chat: Value,
    }
    TextDelta = "text_delta" {
        thread_id: Option<String>,
        content: String,
        thinking: bool,
    }
    ReasoningDelta = "reasoning_delta" {
        thread_id: Option<String>,
        content: String,
    }
    /// The model is still writing this call's arguments.
    ToolPreparing = "tool_preparing" {
        thread_id: Option<String>,
        tool_call_id: String,
        tool_name: String,
        step: Value,
    }
    ToolStart = "tool_start" {
        thread_id: Option<String>,
        tool_call_id: String,
        tool_name: String,
        args: String,
        step: Value,
    }
    ToolProgress = "tool_progress" {
        thread_id: Option<String>,
        tool_call_id: String,
        message: String,
    }
    ToolEnd = "tool_end" {
        thread_id: Option<String>,
        tool_call_id: String,
        tool_name: String,
        result: String,
        helpers: Vec<Value>,
    }
    AdvisorStart = "advisor_start" {
        thread_id: Option<String>,
        call_id: String,
        advisor: String,
        family: String,
        lens: String,
    }
    AdvisorEnd = "advisor_end" {
        thread_id: Option<String>,
        call_id: String,
        advisor: String,
        family: String,
        lens: String,
        verdict: String,
        headline: String,
        points: Vec<String>,
        blind_spots: Vec<String>,
        duration_ms: u64,
    }
    StepCredits = "step_credits" {
        thread_id: Option<String>,
        turn: u32,
        delta: Option<f64>,
    }
    Failed = "error" {
        thread_id: Option<String>,
        content: String,
    }
    /// The reply ended. The flags that do not apply are left out.
    TurnEnd = "turn_end" {
        thread_id: Option<String>,
        message_id: Option<String>,
        stopped: Option<bool>,
        waiting_for_owner: Option<bool>,
        for_owner: Option<bool>,
        needs_owner: Option<bool>,
        /// Set when the pulse says a saved reply again for the reply notice.
        pulse_try: Option<u32>,
        topic_chat: Value,
    }
    ReplyNotice = "reply_notice" {
        thread_id: Option<String>,
        count: u64,
        needs: bool,
        /// The topic whose own chat every counted reply is in (`{id, tag, name}`), else null.
        topic: Value,
    }
    /// A work stream started, moved on or ended (`docs/WORK_STREAMS.md`). `thread_id` is the chat
    /// it reports to.
    StreamUpdate = "stream_update" {
        thread_id: Option<String>,
        stream_thread_id: String,
        /// The owner's message that started it.
        message_id: String,
        title: String,
        status: String,
        /// Set when it starts, so the sender can drop its local copy.
        client_id: Option<String>,
        /// The owner's saved message, sent when it starts.
        user_message: Value,
        /// The answer now in the chat, sent when it ends.
        reply: Value,
    }
    ThreadTitle = "thread_title" {
        thread_id: Option<String>,
        title: String,
    }
    ThreadPrivate = "thread_private" {
        thread_id: Option<String>,
        private: bool,
    }
    MessageStarred = "message_starred" {
        thread_id: Option<String>,
        message_id: String,
        /// Left out when the star came off.
        starred_at: Option<String>,
    }
    ChatRejected = "chat_rejected" {
        thread_id: Option<String>,
        client_id: Option<String>,
        reason: String,
        running: bool,
        /// The send was refused because the app is locked.
        locked: Option<bool>,
        /// What an edit would have dropped: `messages` and `topics`.
        affected: Value,
    }
    /// The server already has a message with this client id.
    ChatDuplicate = "chat_duplicate" {
        thread_id: Option<String>,
        client_id: String,
        message_id: Option<String>,
    }
    SteerAccepted = "steer_accepted" {
        thread_id: Option<String>,
        client_id: Option<String>,
        content: String,
        recorded_via: Option<String>,
    }
    SteerApplied = "steer_applied" {
        thread_id: Option<String>,
        user_message: Value,
        recorded_via: Option<String>,
        client_id: Option<String>,
        source: Option<String>,
        topic: Option<String>,
    }
    SubagentStart = "subagent_start" {
        thread_id: Option<String>,
        run: Value,
    }
    SubagentEnd = "subagent_end" {
        thread_id: Option<String>,
        run_id: Option<String>,
        state: Option<String>,
        run: Value,
    }
    /// The answer to `resume`.
    ReplySoFar = "reply_so_far" {
        thread_id: Option<String>,
        running: bool,
        content: Option<String>,
        message_id: Option<String>,
    }
    /// This client fell behind and missed frames.
    StreamLag = "stream_lag" {
        skipped: u64,
    }
    SessionsSync = "sessions:sync" {
        thread_id: Option<String>,
    }
    /// A message that came in or went out on a chat app.
    RelayMessage = "relay_message" {
        thread_id: Option<String>,
        message_id: String,
        platform: String,
        recorded_via: Option<String>,
        external_id: Option<String>,
        role: String,
        content: String,
        created_at: String,
    }
}

impl ServerFrame {
    /// The frame as JSON. A field with no value is left out, not sent as null.
    pub fn json(&self) -> Value {
        let mut value = serde_json::to_value(self).unwrap_or_default();
        if let Some(object) = value.as_object_mut() {
            object.retain(|_, v| !v.is_null());
        }
        value
    }

    /// The frame as it goes on the socket.
    pub fn wire(&self) -> String {
        self.json().to_string()
    }
}
