//! The person at the computer comes first. HQ leaves the pointer somewhere; if it is somewhere else
//! when HQ comes back, a person moved it, and HQ's clicks and keys are refused until the person has
//! left it alone for a while. Typing with no touch of the mouse or trackpad is not noticed.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::Fail;

/// Pixels the pointer may be off where HQ left it and still be HQ's.
const SLACK: i32 = 4;
/// How long after HQ's last step a moved pointer still means "I am using this now".
const REMEMBER: Duration = Duration::from_secs(5 * 60);
/// How long HQ stays away after the person last moved it.
const HOLD_OFF: Duration = Duration::from_secs(60);

/// The computer's own screen: one for the whole process.
pub(crate) static COMPUTER: Mutex<Watch> = Mutex::new(Watch::new());

pub(crate) const TAKEN: &str = "the person moved the pointer on this computer, so HQ stopped. Do not carry on by yourself: tell them, and continue when they say so.";

pub(crate) struct Watch {
    left: Option<((i32, i32), Instant)>,
    held_off: Option<Instant>,
}

impl Watch {
    pub(crate) const fn new() -> Self {
        Self {
            left: None,
            held_off: None,
        }
    }

    /// Asked before each of HQ's steps, with where the pointer is.
    pub(crate) fn check(&mut self, at: (i32, i32), now: Instant) -> Result<(), Fail> {
        let moved = self.left.is_some_and(|(was, when)| {
            now.saturating_duration_since(when) < REMEMBER
                && ((was.0 - at.0).abs() > SLACK || (was.1 - at.1).abs() > SLACK)
        });
        if moved {
            self.held_off = Some(now + HOLD_OFF);
            self.left = Some((at, now));
        }
        match self.held_off {
            Some(until) if now < until => Err(("taken_over", TAKEN.to_string())),
            // The wait is over: what the person did before it is old news.
            Some(_) => {
                self.held_off = None;
                self.left = None;
                Ok(())
            }
            None => Ok(()),
        }
    }

    /// Where HQ's step left the pointer.
    pub(crate) fn left(&mut self, at: (i32, i32), now: Instant) {
        self.left = Some((at, now));
    }
}
