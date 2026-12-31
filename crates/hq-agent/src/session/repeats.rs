//! Notices a run that is stuck: it asks for the same thing and gets the same answer, over and
//! over, or nothing it tries works.
//!
//! Models get stuck like this: a call fails, and the next step is the same call, or the same guess
//! spelled another way. Nothing else ends it before the time limit, which is hours away, and every
//! step sends the whole chat again.

use std::hash::{DefaultHasher, Hash, Hasher};

use hq_core::types::ToolCall;

/// From this many identical steps in a row on, the model is told.
const TELL_AT: u32 = 3;

/// The run ends at this many. High, because asking a helper how it is doing also looks like this.
const STOP_AT: u32 = 20;

const TOLD: &str = "\n\n[HQ: you have now made this exact call and got this exact answer several \
    times in a row. Doing it again will not change it. Try another way, or tell the owner what is \
    in the way.]";

/// After this many steps in which every call failed, and each time as many have failed again, the
/// model is told.
const TELL_FAILING_EVERY: u32 = 5;

/// The run ends at this many. One call that works starts the count again, so work that goes
/// forward between its failures never gets here.
const STOP_FAILING_AT: u32 = 25;

const TOLD_FAILING: &str = "\n\n[HQ: every call has failed for several steps in a row. Do not \
    guess another variation. Look up what exists first. `diagnose` says what is in the way and \
    how to get past it.]";

/// How the result of a call that failed, or that HQ turned back, starts.
const FAILED: [&str; 2] = ["Error: ", "Not run"];

#[derive(Default)]
pub(super) struct RepeatWatch {
    last: u64,
    in_a_row: u32,
    failing: u32,
}

impl RepeatWatch {
    /// Counts this step, and says so under its last result when it repeats the ones before it or
    /// is one more in which nothing worked.
    pub(super) fn note(&mut self, calls: &[ToolCall], results: &mut [(String, Option<String>)]) {
        let mut hasher = DefaultHasher::new();
        for call in calls {
            (&call.name, call.arguments.to_string()).hash(&mut hasher);
        }
        for (text, _) in results.iter() {
            text.hash(&mut hasher);
        }
        let step = hasher.finish();
        self.in_a_row = if step == self.last {
            self.in_a_row + 1
        } else {
            1
        };
        self.last = step;
        self.failing = if results
            .iter()
            .all(|(text, _)| FAILED.iter().any(|f| text.starts_with(f)))
        {
            self.failing + 1
        } else {
            0
        };
        let told = if self.in_a_row >= TELL_AT {
            TOLD
        } else if self.failing > 0 && self.failing.is_multiple_of(TELL_FAILING_EVERY) {
            TOLD_FAILING
        } else {
            return;
        };
        if let Some((text, _)) = results.last_mut() {
            text.push_str(told);
        }
    }

    /// Why the run should end here, in the owner's words, once it is stuck.
    pub(super) fn stuck(&self) -> Option<&'static str> {
        if self.in_a_row >= STOP_AT {
            Some("HQ stopped here: it kept asking for the same thing and getting the same answer.")
        } else if self.failing >= STOP_FAILING_AT {
            Some("HQ stopped here: nothing it tried was working, 25 steps in a row.")
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(watch: &mut RepeatWatch, path: &str, answer: &str) -> String {
        let call = ToolCall {
            id: uuid::Uuid::new_v4().to_string(),
            name: "read".into(),
            arguments: serde_json::json!({ "path": path }),
        };
        let mut results = vec![(answer.to_string(), None)];
        watch.note(&[call], &mut results);
        results.remove(0).0
    }

    #[test]
    fn the_third_identical_step_is_pointed_out_and_the_twentieth_ends_the_run() {
        let mut watch = RepeatWatch::default();
        assert_eq!(step(&mut watch, "a", "no such file"), "no such file");
        assert_eq!(step(&mut watch, "a", "no such file"), "no such file");
        assert!(step(&mut watch, "a", "no such file").contains("several times in a row"));
        for _ in 3..STOP_AT - 1 {
            step(&mut watch, "a", "no such file");
        }
        assert_eq!(watch.stuck(), None);
        step(&mut watch, "a", "no such file");
        assert!(watch.stuck().unwrap().contains("the same answer"));
    }

    #[test]
    fn another_call_or_another_answer_starts_the_count_again() {
        let mut watch = RepeatWatch::default();
        for answer in ["10%", "20%", "30%", "40%"] {
            assert_eq!(step(&mut watch, "a", answer), answer);
        }
        for path in ["b", "a", "b", "a"] {
            assert_eq!(step(&mut watch, path, "same"), "same");
        }
    }

    #[test]
    fn guesses_that_all_fail_are_pointed_out_and_then_ended() {
        let mut watch = RepeatWatch::default();
        for n in 1..STOP_FAILING_AT {
            let path = format!("guess-{n}");
            let told = step(&mut watch, &path, &format!("Error: no note {path}"));
            assert_eq!(
                told.contains("every call has failed"),
                n % TELL_FAILING_EVERY == 0,
                "step {n}"
            );
            assert_eq!(watch.stuck(), None);
        }
        step(&mut watch, "one-more", "Error: no note");
        assert!(watch.stuck().unwrap().contains("25 steps"));
    }

    #[test]
    fn one_call_that_works_starts_the_failures_again() {
        let mut watch = RepeatWatch::default();
        for n in 0..STOP_FAILING_AT * 3 {
            let answer = if n % 10 == 9 { "done" } else { "Error: no" };
            step(&mut watch, &n.to_string(), answer);
            assert_eq!(watch.stuck(), None);
        }
    }
}
