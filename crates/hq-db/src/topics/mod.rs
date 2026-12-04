//! Topics: a view over the messages of the one main chat (`docs/TOPICS_CONTRACT.md`).
//!
//! A topic never moves or copies a message. The tables (R2) record which messages belong to which
//! topic and which stretches the owner or HQ folded; this module is where their code lives, so
//! `chat.rs` stays small. Do not call a topic a thread in code: `chat_threads`, `thread_id` and
//! `/api/threads` already mean chats.
//!
//! Today this module holds the client contract only: [`wire`] is the JSON the server sends and
//! accepts, with tests that pin its shape.

pub mod wire;
