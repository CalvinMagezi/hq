//! Notices a run that asks for the same thing and gets the same answer, over and over.
//!
//! Models get stuck like this: a call fails, and the next step is the same call. Nothing else ends
//! it before the time limit, and every step sends the whole chat again.

use std::hash::{DefaultHasher, Hash, Hasher};

use hq_core::types::ToolCall;

/// From this many identical steps in a row on, the model is told.
const TELL_AT: u32 = 3;

/// The run ends at this many. High, because asking a helper how it is doing also looks like this.
const STOP_AT: u32 = 20;

const TOLD: &str = "\n\n[HQ: you have now made this exact call and got this exact answer several \
    times in a row. Doing it again will not change it. Try another way, or tell the owner what is \
    in the way.]";

#[derive(Default)]
pub(super) struct RepeatWatch {
    last: u64,
    in_a_row: u32,
}

impl RepeatWatch {
    /// Counts this step, and says so under its last result when it repeats the ones before it.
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
        if self.in_a_row >= TELL_AT
            && let Some((text, _)) = results.last_mut()
        {
            text.push_str(TOLD);
        }
    }

    pub(super) fn stuck(&self) -> bool {
        self.in_a_row >= STOP_AT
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
        assert!(!watch.stuck());
        step(&mut watch, "a", "no such file");
        assert!(watch.stuck());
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
}
