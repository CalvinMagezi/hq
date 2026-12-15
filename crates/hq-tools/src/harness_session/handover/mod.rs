//! `harness_session_handover`: moving a task's work from one helper session to the next without
//! losing what it did, forking its history or opening a second pull request.
//!
//! Four paths ([`decide::Path`]): one helper to another on the same computer, the owner's
//! computer to `hq-edge` (gracefully, or after it dropped off), and `hq-edge` back to a helper on
//! the owner's computer. [`decide`] holds every rule as a pure function; [`engine`] acts on the
//! answer through the [`engine::World`] seam; [`live`] is the real world and [`tool`] the MCP tool.
//! The structured packet is `hq_db::tasks::HandoverPacket`, stored on the task checkpoint.
//!
//! Guardrails: at most two automatic hand-overs per task per hour (then the task is blocked), a
//! stop for review when two different harnesses hit the same error, lanes resting in
//! `lane_health` are never chosen, and a computer that dropped off with unpushed work is waited
//! for rather than forked.

pub mod brief;
pub mod decide;
pub mod engine;
pub mod live;
#[cfg(test)]
mod tests;
pub mod tool;

/// The harness name of the native edge worker.
pub const EDGE: &str = super::edge::HARNESS;
