//! Ends what helpers and commands left running, for Stop everything.
//!
//! Ending a helper ends its terminal and what still belongs to it. A program it detached (a server
//! started in the background) belongs to nobody after that: on Linux it goes with the helper's
//! sandbox, on a Mac it stays. The host knows those by the mark it puts on everything it starts,
//! lists them in its look, and stops only what is on that list.

use hq_core::machine_ops::{MAX_STOP, Op, OpsLook, OpsReport, Outcome, Proc};
use std::collections::BTreeSet;
use std::time::Duration;

use super::Link;
use crate::agent_host::AgentHostError;

/// Looks taken before a computer is given up on. A helper that was just stopped has two seconds to
/// end by itself, and what it leaves is on the list only after that.
const LOOKS: usize = 4;
const BETWEEN_LOOKS: Duration = Duration::from_millis(1500);

/// What the owner's press ends here: programs whose helper is gone and commands HQ is running. Not
/// what runs in a terminal that is still open, which may be the owner's own.
fn is_ours_to_end(p: &Proc) -> bool {
    p.left_over || p.from == hq_core::machine_ops::FROM_A_COMMAND
}

/// Ends them on one computer. `Ok` with how many ended, `Err` with why some are still running.
pub fn end_on(link: &dyn Link) -> Result<usize, String> {
    end_with(link, BETWEEN_LOOKS)
}

pub(super) fn end_with(link: &dyn Link, wait: Duration) -> Result<usize, String> {
    let mut ended = BTreeSet::new();
    let mut left = 0;
    for look in 0..LOOKS {
        if look > 0 {
            std::thread::sleep(wait);
        }
        let raw = match link.look() {
            Ok(raw) => raw,
            // Nothing HQ started can be asked after: an old host, or one that is off.
            Err(AgentHostError::Unreachable { .. }) => return Ok(ended.len()),
            Err(AgentHostError::Api { code, .. })
                if matches!(
                    code.as_str(),
                    "unsupported" | "unknown_method" | "test_isolation"
                ) =>
            {
                return Ok(ended.len());
            }
            Err(e) => return Err(e.to_string()),
        };
        let seen: OpsLook = serde_json::from_value(raw)
            .map_err(|_| "it answered with something HQ cannot read".to_string())?;
        let ids: Vec<String> = seen
            .processes
            .into_iter()
            .filter(is_ours_to_end)
            .map(|p| p.id)
            .collect();
        left = ids.len();
        for some in ids.chunks(MAX_STOP) {
            let op = serde_json::to_value(Op::StopProcesses { ids: some.to_vec() })
                .map_err(|e| e.to_string())?;
            let raw = link.apply(&op).map_err(|e| e.to_string())?;
            let report: OpsReport = serde_json::from_value(raw)
                .map_err(|_| "it answered with something HQ cannot read".to_string())?;
            for r in report.results {
                if r.outcome == Outcome::Done {
                    ended.insert(r.id);
                    left -= 1;
                }
            }
        }
    }
    if left > 0 {
        return Err(format!("{left} of them did not end"));
    }
    Ok(ended.len())
}

/// Ends them on every connected computer, side by side. How many ended, and a line for each
/// computer where some are still running.
pub fn end_everywhere() -> (usize, Vec<String>) {
    let Ok(hosts) = crate::agent_host::all_hosts() else {
        return (0, Vec::new());
    };
    let outcomes: Vec<(String, Result<usize, String>)> = std::thread::scope(|scope| {
        let asked: Vec<_> = hosts
            .iter()
            .map(|h| (h.name().to_string(), scope.spawn(move || end_on(h))))
            .collect();
        asked
            .into_iter()
            .map(|(name, t)| {
                let outcome = t.join();
                (
                    name,
                    outcome.unwrap_or_else(|_| Err("it did not finish".into())),
                )
            })
            .collect()
    });
    let mut ended = 0;
    let mut failed = Vec::new();
    for (name, outcome) in outcomes {
        match outcome {
            Ok(n) => ended += n,
            Err(why) => failed.push(format!("programs HQ started on {name} still run ({why})")),
        }
    }
    (ended, failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::sync::Mutex;

    /// A computer where each stopped program is gone at the next look, except `stubborn`.
    struct Computer {
        running: Mutex<Vec<Value>>,
        asked: Mutex<Vec<String>>,
    }

    fn proc(id: &str, left_over: bool, from: &str) -> Value {
        json!({ "id": id, "name": "node", "cpu_percent": 1.0, "memory_bytes": 1u64,
            "age_secs": 5, "left_over": left_over, "from": from })
    }

    impl Computer {
        fn with(running: Vec<Value>) -> Self {
            Self {
                running: Mutex::new(running),
                asked: Mutex::default(),
            }
        }
    }

    impl Link for Computer {
        fn name(&self) -> &str {
            "macbook"
        }
        fn look(&self) -> Result<Value, AgentHostError> {
            Ok(
                json!({ "schema": 1, "taken_at": 1, "helpers_busy": 0, "services": [],
                "processes": *self.running.lock().unwrap(),
                "power": { "sleep": { "allowed": true }, "restart": { "allowed": true },
                    "comes_back": true } }),
            )
        }
        fn apply(&self, op: &Value) -> Result<Value, AgentHostError> {
            let ids: Vec<String> = serde_json::from_value(op["ids"].clone()).unwrap();
            assert!(ids.len() <= MAX_STOP);
            let results: Vec<Value> = ids
                .iter()
                .map(|id| {
                    let stays = id.starts_with("stubborn");
                    json!({ "id": id, "outcome": if stays { "failed" } else { "done" } })
                })
                .collect();
            self.running.lock().unwrap().retain(|p| {
                let id = p["id"].as_str().unwrap();
                id.starts_with("stubborn") || !ids.iter().any(|i| i == id)
            });
            self.asked.lock().unwrap().extend(ids);
            Ok(json!({ "schema": 1, "results": results }))
        }
    }

    #[test]
    fn left_over_programs_and_running_commands_end_and_open_terminals_stay() {
        let mut running: Vec<Value> = (0..13)
            .map(|i| proc(&format!("node:{i}:9"), true, ""))
            .collect();
        running.push(proc(
            "cargo:50:9",
            false,
            hq_core::machine_ops::FROM_A_COMMAND,
        ));
        running.push(proc("vim:60:9", false, "my-terminal"));
        let mac = Computer::with(running);
        assert_eq!(end_with(&mac, Duration::ZERO), Ok(14));
        assert_eq!(mac.running.lock().unwrap().len(), 1);
        assert!(!mac.asked.lock().unwrap().contains(&"vim:60:9".to_string()));
    }

    #[test]
    fn one_that_does_not_end_is_said() {
        let mac = Computer::with(vec![
            proc("stubborn:1:1", true, ""),
            proc("node:2:1", true, ""),
        ]);
        let said = end_with(&mac, Duration::ZERO).unwrap_err();
        assert!(said.contains("1 of them"), "{said}");
    }
}
