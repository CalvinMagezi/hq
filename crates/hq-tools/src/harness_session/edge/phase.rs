//! The phases of a native `hq-edge` session, in the order the machine walks them.

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Cloning,
    Editing,
    Publishing,
    WaitingCi,
    DiagnosingCi,
    FixingCi,
    ReadyForReview,
    Blocked,
    HandedOver,
    /// The owner asked it to stop.
    Stopped,
}

impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Phase::Cloning => "cloning",
            Phase::Editing => "editing",
            Phase::Publishing => "publishing",
            Phase::WaitingCi => "waiting_ci",
            Phase::DiagnosingCi => "diagnosing_ci",
            Phase::FixingCi => "fixing_ci",
            Phase::ReadyForReview => "ready_for_review",
            Phase::Blocked => "blocked",
            Phase::HandedOver => "handed_over",
            Phase::Stopped => "stopped",
        }
    }

    pub fn parse(word: &str) -> Option<Self> {
        [
            Phase::Cloning,
            Phase::Editing,
            Phase::Publishing,
            Phase::WaitingCi,
            Phase::DiagnosingCi,
            Phase::FixingCi,
            Phase::ReadyForReview,
            Phase::Blocked,
            Phase::HandedOver,
            Phase::Stopped,
        ]
        .into_iter()
        .find(|p| p.as_str() == word)
    }

    /// Nothing runs after these.
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Phase::ReadyForReview | Phase::Blocked | Phase::HandedOver | Phase::Stopped
        )
    }

    /// Whether the model takes part in this phase. Every other phase costs no tokens.
    pub fn uses_model(self) -> bool {
        matches!(self, Phase::Editing | Phase::FixingCi)
    }
}

impl fmt::Display for Phase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
