//! Shared by the Topics measurement tests (`fold_recall.rs`, `topic_recall.rs`).
//!
//! Every binary under `tests/` compiles this on its own and uses a different part of it, so the
//! unused-item lint is off here.
#![allow(dead_code)]

pub mod topics;
