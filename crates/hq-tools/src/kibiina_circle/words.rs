//! The eight words that open a new circle, on their way to the owner's screen.
//!
//! They live only here, in this process's memory, for [`KEEP`] or until the owner says they are
//! written down. They are never in a database, a log, a tool result or a model's context: the
//! only way out is the owner's own route (`hq-web`'s `kibiina_api`). A restart drops them, and
//! `kibiina new-words` on the computer makes a new set.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::Serialize;
use zeroize::Zeroizing;

pub const KEEP: Duration = Duration::from_secs(30 * 60);

struct Held {
    circle: String,
    computer: String,
    words: Zeroizing<Vec<String>>,
    since: Instant,
}

/// What may be said about words that wait: never the words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Waiting {
    pub circle: String,
    pub computer: String,
    pub seconds_left: u64,
}

#[derive(Default)]
pub struct Words(Mutex<Option<Held>>);

/// The one place this process keeps them.
pub fn words() -> &'static Words {
    static WORDS: Words = Words(Mutex::new(None));
    &WORDS
}

impl Words {
    /// The held words, after dropping any that are too old.
    fn fresh(&self) -> MutexGuard<'_, Option<Held>> {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if held.as_ref().is_some_and(|h| h.since.elapsed() >= KEEP) {
            *held = None;
        }
        held
    }

    pub fn hold(&self, circle: &str, computer: &str, words: Vec<String>) {
        *self.fresh() = Some(Held {
            circle: circle.to_string(),
            computer: computer.to_string(),
            words: Zeroizing::new(words),
            since: Instant::now(),
        });
    }

    pub fn waiting(&self) -> Option<Waiting> {
        self.fresh().as_ref().map(|h| Waiting {
            circle: h.circle.clone(),
            computer: h.computer.clone(),
            seconds_left: KEEP.saturating_sub(h.since.elapsed()).as_secs(),
        })
    }

    /// The words, for the owner's screen and nothing else.
    pub fn show(&self) -> Option<Zeroizing<Vec<String>>> {
        self.fresh().as_ref().map(|h| h.words.clone())
    }

    /// The owner has them written down: forget them. Whether there were any.
    pub fn done(&self) -> bool {
        self.fresh().take().is_some()
    }
}
