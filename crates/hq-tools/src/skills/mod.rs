//! Skill loading — parse SKILL.md files, list/load skills as tools.

pub mod builtin;
mod evidence_proposal;
mod hints;
pub mod hold;
mod proposals;
mod rank;
mod security;
mod telemetry;
mod tools;
mod widening;

pub use evidence_proposal::{PROPOSAL_FILE, render_proposal, write_evidence_proposal};
pub use hints::*;
pub use proposals::*;
pub use security::*;
pub use telemetry::log_skill_load;
pub use tools::*;
pub use widening::*;

#[cfg(test)]
mod tests;
