//! How often a chat reply read several things one after another, each with its own model call.
//!
//! A read is a search, list or read tool. When a reply asks for reads in one model call, waits,
//! and asks for more in the next, every one of those calls sends the whole prompt again. This
//! counts how often that happens, so a script that does the reads in one step is built only if
//! it would save something.
//!
//! It reads the timing spans already saved on each reply (model calls and tool calls, in order)
//! and stores nothing. Counts and byte totals only: no tool names, arguments or text.

use anyhow::Result;
use rusqlite::{Connection, params};
use serde::Serialize;
use serde_json::Value;

/// Reads in a row from which a run counts.
const RUN_LENGTH: usize = 3;

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct ReadRuns {
    /// Saved replies that carry timings.
    pub replies: u64,
    pub replies_using_tools: u64,
    pub model_calls: u64,
    /// Replies with a run of [`RUN_LENGTH`] or more reads and nothing else between them, whether
    /// one model call asked for them together or several did.
    pub replies_with_run: u64,
    /// Of those, replies where a run took more than one model call.
    pub replies_with_chain: u64,
    /// Model calls one script per run would have removed, at most: a model that has to think
    /// between two reads still needs its own call.
    pub calls_saved_at_most: u64,
    /// Bytes of tool results that the runs sent to the model, and that all tools sent.
    pub run_bytes: u64,
    pub tool_bytes: u64,
}

/// One model call's tool calls.
#[derive(Default)]
struct Step {
    reads: usize,
    others: usize,
    bytes: u64,
}

impl ReadRuns {
    fn add_reply(&mut self, spans: &[Value], is_read: impl Fn(&str) -> bool) {
        let mut steps: Vec<Step> = Vec::new();
        for span in spans {
            match span["kind"].as_str() {
                Some("model") => steps.push(Step::default()),
                Some("tool") => {
                    let Some(step) = steps.last_mut() else {
                        continue;
                    };
                    let bytes = span["bytes_out"].as_u64().unwrap_or(0);
                    step.bytes += bytes;
                    self.tool_bytes += bytes;
                    if is_read(span["name"].as_str().unwrap_or_default()) {
                        step.reads += 1;
                    } else {
                        step.others += 1;
                    }
                }
                _ => {}
            }
        }
        if steps.is_empty() {
            return;
        }
        self.replies += 1;
        self.model_calls += steps.len() as u64;
        if steps.iter().any(|s| s.reads + s.others > 0) {
            self.replies_using_tools += 1;
        }

        let (mut found, mut chained) = (false, false);
        // A run is consecutive model calls that asked for reads and nothing else.
        let only_reads = |s: &Step| s.reads > 0 && s.others == 0;
        for run in steps.chunk_by(|a, b| only_reads(a) && only_reads(b)) {
            if !run.iter().all(only_reads)
                || run.iter().map(|s| s.reads).sum::<usize>() < RUN_LENGTH
            {
                continue;
            }
            found = true;
            chained |= run.len() > 1;
            self.calls_saved_at_most += run.len() as u64 - 1;
            self.run_bytes += run.iter().map(|s| s.bytes).sum::<u64>();
        }
        self.replies_with_run += u64::from(found);
        self.replies_with_chain += u64::from(chained);
    }
}

/// The read runs of replies saved since `since` (RFC 3339, UTC). `is_read` says which tool names
/// only search, list or read.
pub fn read_runs(
    conn: &Connection,
    since: &str,
    is_read: impl Fn(&str) -> bool,
) -> Result<ReadRuns> {
    let mut stmt = conn.prepare(
        "SELECT json_extract(meta, '$.timings.spans') FROM chat_messages
          WHERE role = 'assistant' AND created_at >= ?1
            AND CASE WHEN json_valid(meta) THEN json_type(meta, '$.timings.spans') END = 'array'",
    )?;
    let mut out = ReadRuns::default();
    let mut rows = stmt.query(params![since])?;
    while let Some(row) = rows.next()? {
        let spans: String = row.get(0)?;
        if let Ok(spans) = serde_json::from_str::<Vec<Value>>(&spans) {
            out.add_reply(&spans, &is_read);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;
    use serde_json::json;

    fn model() -> Value {
        json!({"kind": "model"})
    }

    fn tool(name: &str, bytes: u64) -> Value {
        json!({"kind": "tool", "name": name, "bytes_out": bytes})
    }

    fn of(spans: &[Value]) -> ReadRuns {
        let mut out = ReadRuns::default();
        out.add_reply(spans, |n| n == "read" || n == "search");
        out
    }

    #[test]
    fn a_chain_of_reads_saves_all_but_one_of_its_model_calls() {
        let got = of(&[
            model(),
            tool("search", 10),
            model(),
            tool("read", 20),
            model(),
            tool("read", 30),
            model(),
        ]);
        assert_eq!(
            got,
            ReadRuns {
                replies: 1,
                replies_using_tools: 1,
                model_calls: 4,
                replies_with_run: 1,
                replies_with_chain: 1,
                calls_saved_at_most: 2,
                run_bytes: 60,
                tool_bytes: 60,
            }
        );
    }

    #[test]
    fn reads_asked_for_together_are_a_run_that_saves_no_call() {
        let got = of(&[
            model(),
            tool("read", 1),
            tool("read", 1),
            tool("read", 1),
            model(),
        ]);
        assert_eq!(
            (
                got.replies_with_run,
                got.replies_with_chain,
                got.calls_saved_at_most
            ),
            (1, 0, 0)
        );
    }

    #[test]
    fn a_change_between_reads_breaks_the_run() {
        let got = of(&[
            model(),
            tool("read", 5),
            model(),
            tool("read", 5),
            model(),
            tool("write", 5),
            model(),
            tool("read", 5),
            // A read beside a change in one call is not a step a script could take over.
            model(),
            tool("read", 5),
            tool("write", 5),
            model(),
        ]);
        assert_eq!((got.replies_with_run, got.calls_saved_at_most), (0, 0));
        assert_eq!((got.run_bytes, got.tool_bytes), (0, 30));
    }

    #[test]
    fn only_saved_replies_inside_the_window_are_counted() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            let thread = crate::chat::create_thread(c, "t", "chat", "owner")?;
            let meta = json!({"timings": {"spans": [model(), tool("read", 1)]}});
            for role in ["assistant", "user"] {
                crate::chat::add_message_with_meta(c, &thread.thread_id, role, "x", Some(&meta))?;
            }
            crate::chat::add_message_with_meta(c, &thread.thread_id, "assistant", "y", None)?;
            assert_eq!(read_runs(c, "2000-01-01", |_| true)?.replies, 1);
            assert_eq!(read_runs(c, "9999-01-01", |_| true)?.replies, 0);
            Ok(())
        })
        .unwrap();
    }
}
