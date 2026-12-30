//! Every wait of a talk in one place, so numbers measured on a real machine change values here and
//! no code.

use serde::{Deserialize, Serialize};

/// The sample rate everything that hears works at.
pub const RATE: usize = 16_000;
/// Samples in one frame of sound: what the speech detector takes at a time (32 ms).
pub const FRAME: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Timing {
    /// Quiet needed before asking whether the person has finished.
    pub pause_ms: u64,
    /// Quiet after which the turn is over, whatever the check says.
    pub give_up_ms: u64,
    /// The same two while the person thinks aloud, as when a plan is made.
    pub patient_pause_ms: u64,
    pub patient_give_up_ms: u64,
    /// How much of the latest sound the check looks at.
    pub check_window_ms: u64,
    /// Sound from just before speech was noticed that is still heard, so a first word is whole.
    pub lead_ms: u64,
    /// Quiet needed before HQ brings something up by itself.
    pub settle_ms: u64,
    /// Letters after which the first part of an answer may be said at a comma.
    pub first_part_chars: usize,
    /// Words that stand still for this long are looked up while the person may still go on.
    pub ahead_ms: u64,
    /// How long the front voice waits for that look before it answers without it.
    pub ahead_wait_ms: u64,
    /// Quiet after a question before the person is told that the answer is coming.
    pub meanwhile_ms: u64,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            pause_ms: 200,
            give_up_ms: 1_200,
            patient_pause_ms: 900,
            patient_give_up_ms: 3_000,
            check_window_ms: 8_000,
            lead_ms: 350,
            settle_ms: 900,
            first_part_chars: 24,
            ahead_ms: 250,
            ahead_wait_ms: 1_200,
            meanwhile_ms: 4_000,
        }
    }
}
