//! Tiny models, shadow only (TINY-0). A small head on this machine runs beside a call HQ already
//! makes, and the two answers are stored side by side so there is a measured number before any
//! head is allowed to take a call over. Nothing here acts: no caller reads a head's answer.
//!
//! - [`site`]: the call sites, what each is compared with, and the bar each must reach.
//! - [`head`]: a nearest-neighbour vote over the embedding (`local_embed`) of earlier inputs.
//! - [`observe`]: the one entry point a call site uses ([`label`], [`text`]).
//! - [`needs_owner`]: the one site whose reference is read off the chat later.
//! - [`report`]: `hq tiny report`.
//!
//! Everything is local: the embedding is the on-device static model, and a run keeps a hash and
//! numbers, never the text. The rows are pruned after `tiny_models.retention_days`.

pub mod head;
pub mod needs_owner;
pub mod observe;
pub mod report;
pub mod site;

pub use observe::{label, text};
