//! What a chat turn costs call by call: how many model calls a turn makes, how big the first one
//! is against the ones that follow, and how much of each the provider served from its cache.
//!
//! The spend ledger already has one row per call with the session id (one session per turn) and
//! the time, so this is a read over `task_outcomes` and stores nothing. Counts and token totals
//! only: no message text, no tool names, nothing a turn said.
//!
//! The split exists to tell two causes of a low cache share apart. If the first call of a turn
//! is cold and the calls after it are warm, the provider's cache is expiring between turns and
//! only a smaller or rarer first call helps. If the calls after the first are cold too, the front
//! of the request is changing inside a turn, which is a bug in how HQ builds it.

use anyhow::Result;
use rusqlite::{Connection, params};
use serde::Serialize;

/// Origins that send the whole chat to the model: a typed turn and a turn HQ started itself.
/// They share one provider cache, so the gap between calls is read across both.
const CHAT_ORIGINS: [&str; 2] = ["chat", "chat.auto"];

/// How long since the last chat call, for the first call of a turn.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Gap {
    None,
    Under2Min,
    TwoToTenMin,
    OverTenMin,
}

impl Gap {
    const ALL: [Gap; 4] = [Gap::Under2Min, Gap::TwoToTenMin, Gap::OverTenMin, Gap::None];

    fn of(seconds_since_last: Option<i64>) -> Self {
        match seconds_since_last {
            None => Gap::None,
            Some(s) if s < 120 => Gap::Under2Min,
            Some(s) if s < 600 => Gap::TwoToTenMin,
            Some(_) => Gap::OverTenMin,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Gap::None => "no earlier call in the window",
            Gap::Under2Min => "under 2 min after the last call",
            Gap::TwoToTenMin => "2 to 10 min after",
            Gap::OverTenMin => "over 10 min after",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct CallStats {
    pub calls: i64,
    pub avg_input_tokens: f64,
    pub cache_hit_rate: Option<f64>,
    pub uncached_input_tokens: i64,
    /// Calls that read nothing at all from the cache.
    pub cold_calls: i64,
}

/// One model's share of the same calls: providers cache differently, and only this tells them
/// apart.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ModelRow {
    pub model: String,
    pub first_call: CallStats,
    pub follow_up_calls: CallStats,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct GapRow {
    pub gap: &'static str,
    #[serde(flatten)]
    pub stats: CallStats,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TurnShape {
    pub origin: String,
    pub turns: i64,
    pub calls: i64,
    pub calls_per_turn: f64,
    pub first_call: CallStats,
    pub follow_up_calls: CallStats,
    /// Turns that made more than one call, and how many input tokens the last call of such a
    /// turn held beyond its first on average: what the tool results of one turn add to the
    /// request, the part a smaller prompt cannot touch.
    pub multi_call_turns: i64,
    pub avg_growth_tokens: f64,
    /// The first calls again, by how long the chat had been quiet before each.
    pub first_call_by_gap: Vec<GapRow>,
    /// First and later calls again, by model.
    pub by_model: Vec<ModelRow>,
}

#[derive(Default)]
struct Sum {
    calls: i64,
    input: i64,
    cached: i64,
    cold: i64,
}

impl Sum {
    fn add(&mut self, input: i64, cached: i64) {
        self.calls += 1;
        self.input += input;
        self.cached += cached.min(input);
        self.cold += i64::from(cached == 0);
    }

    fn stats(&self) -> CallStats {
        CallStats {
            calls: self.calls,
            avg_input_tokens: if self.calls > 0 {
                self.input as f64 / self.calls as f64
            } else {
                0.0
            },
            cache_hit_rate: (self.input > 0).then(|| self.cached as f64 / self.input as f64),
            uncached_input_tokens: self.input - self.cached,
            cold_calls: self.cold,
        }
    }
}

struct Call {
    origin: String,
    session: String,
    at: i64,
    input: i64,
    cached: i64,
    model: String,
}

/// The shape of chat turns recorded since `since`, one row per chat origin that has any.
pub fn chat_turn_shapes(conn: &Connection, since: i64) -> Result<Vec<TurnShape>> {
    let mut stmt = conn.prepare(
        "SELECT origin, session_id, recorded_at, input_tokens, cache_read_tokens, model
         FROM task_outcomes
         WHERE recorded_at >= ?1 AND success = 1 AND input_tokens > 0
           AND origin IN (?2, ?3)
         ORDER BY recorded_at, id",
    )?;
    let calls = stmt
        .query_map(params![since, CHAT_ORIGINS[0], CHAT_ORIGINS[1]], |r| {
            Ok(Call {
                origin: r.get(0)?,
                session: r.get(1)?,
                at: r.get(2)?,
                input: r.get(3)?,
                cached: r.get::<_, Option<i64>>(4)?.unwrap_or(0),
                model: r.get::<_, Option<String>>(5)?.unwrap_or_default(),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(shapes_of(&calls))
}

fn shapes_of(calls: &[Call]) -> Vec<TurnShape> {
    struct Acc {
        turns: i64,
        multi: i64,
        growth: i64,
        first: Sum,
        follow: Sum,
        by_gap: [Sum; 4],
        by_model: std::collections::BTreeMap<String, (Sum, Sum)>,
    }
    let mut seen_sessions = std::collections::HashSet::new();
    let mut accs: Vec<(&str, Acc)> = CHAT_ORIGINS
        .iter()
        .map(|o| {
            (
                *o,
                Acc {
                    turns: 0,
                    multi: 0,
                    growth: 0,
                    first: Sum::default(),
                    follow: Sum::default(),
                    by_gap: Default::default(),
                    by_model: Default::default(),
                },
            )
        })
        .collect();
    let mut last_at: Option<i64> = None;
    // Per turn: the input of its first call, and of its latest one.
    let mut span: std::collections::HashMap<&str, (i64, i64)> = std::collections::HashMap::new();
    for c in calls {
        let Some((_, acc)) = accs.iter_mut().find(|(o, _)| *o == c.origin) else {
            continue;
        };
        if seen_sessions.insert(c.session.as_str()) {
            acc.turns += 1;
            acc.first.add(c.input, c.cached);
            let model = acc.by_model.entry(c.model.clone()).or_default();
            model.0.add(c.input, c.cached);
            let gap = Gap::of(last_at.map(|t| (c.at - t).max(0)));
            span.insert(c.session.as_str(), (c.input, c.input));
            let slot = Gap::ALL.iter().position(|g| *g == gap).unwrap_or(0);
            acc.by_gap[slot].add(c.input, c.cached);
        } else {
            acc.follow.add(c.input, c.cached);
            let model = acc.by_model.entry(c.model.clone()).or_default();
            model.1.add(c.input, c.cached);
            if let Some(entry) = span.get_mut(c.session.as_str()) {
                entry.1 = c.input;
            }
        }
        last_at = Some(c.at);
    }
    for c in calls {
        // One pass per turn: its first call is the one that opened the span entry.
        if let Some((first, last)) = span.remove(c.session.as_str())
            && last != first
            && let Some((_, acc)) = accs.iter_mut().find(|(o, _)| *o == c.origin)
        {
            acc.multi += 1;
            acc.growth += last - first;
        }
    }
    accs.into_iter()
        .filter(|(_, a)| a.turns > 0)
        .map(|(origin, a)| {
            let total = a.first.calls + a.follow.calls;
            TurnShape {
                origin: origin.to_string(),
                turns: a.turns,
                calls: total,
                calls_per_turn: total as f64 / a.turns as f64,
                first_call: a.first.stats(),
                follow_up_calls: a.follow.stats(),
                multi_call_turns: a.multi,
                avg_growth_tokens: if a.multi > 0 {
                    a.growth as f64 / a.multi as f64
                } else {
                    0.0
                },
                first_call_by_gap: Gap::ALL
                    .iter()
                    .zip(a.by_gap.iter())
                    .filter(|(_, s)| s.calls > 0)
                    .map(|(g, s)| GapRow {
                        gap: g.label(),
                        stats: s.stats(),
                    })
                    .collect(),
                by_model: a
                    .by_model
                    .into_iter()
                    .map(|(model, (first, follow))| ModelRow {
                        model,
                        first_call: first.stats(),
                        follow_up_calls: follow.stats(),
                    })
                    .collect(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;
    use crate::task_outcomes::{TaskOutcome, insert};

    const T0: i64 = 1_800_000_000;

    fn call(db: &Database, session: &str, origin: &str, at: i64, input: i64, cached: i64) {
        let mut o = TaskOutcome::now(session, 0, "m", "p", "tool_use");
        o.origin = origin.to_string();
        o.recorded_at = at;
        o.input_tokens = Some(input);
        o.cache_read_tokens = cached;
        db.with_conn(|c| insert(c, &o)).unwrap();
    }

    fn shapes(db: &Database) -> Vec<TurnShape> {
        db.with_conn(|c| chat_turn_shapes(c, T0 - 10)).unwrap()
    }

    #[test]
    fn a_cold_first_call_and_warm_follow_ups_show_as_a_cache_that_expires() {
        let db = Database::open_memory().unwrap();
        // Turn a: cold first call, two warm follow-ups. Turn b, an hour later: cold again.
        call(&db, "a", "chat", T0, 40_000, 0);
        call(&db, "a", "chat", T0 + 5, 42_000, 40_000);
        call(&db, "a", "chat", T0 + 10, 44_000, 42_000);
        call(&db, "b", "chat", T0 + 3_600, 40_000, 0);
        let s = shapes(&db);
        assert_eq!(s.len(), 1);
        let chat = &s[0];
        assert_eq!(chat.origin, "chat");
        assert_eq!(chat.turns, 2);
        assert_eq!(chat.calls, 4);
        assert_eq!(chat.calls_per_turn, 2.0);
        assert_eq!(chat.first_call.calls, 2);
        assert_eq!(chat.first_call.cache_hit_rate, Some(0.0));
        assert_eq!(chat.follow_up_calls.calls, 2);
        assert_eq!(chat.multi_call_turns, 1);
        assert_eq!(chat.avg_growth_tokens, 4_000.0);
        assert!(chat.follow_up_calls.cache_hit_rate.unwrap() > 0.9);
        assert_eq!(chat.first_call.cold_calls, 2);
        assert_eq!(chat.follow_up_calls.cold_calls, 0);
        assert_eq!(chat.by_model.len(), 1);
        assert_eq!(chat.by_model[0].model, "m");
        assert_eq!(chat.by_model[0].follow_up_calls, chat.follow_up_calls);
        let gaps: Vec<_> = chat.first_call_by_gap.iter().map(|g| g.gap).collect();
        assert_eq!(gaps, ["over 10 min after", "no earlier call in the window"]);
    }

    #[test]
    fn calls_of_both_chat_origins_share_one_gap_clock() {
        let db = Database::open_memory().unwrap();
        call(&db, "typed", "chat", T0, 30_000, 0);
        // A helper-driven turn a minute later reads the same cache.
        call(&db, "auto", "chat.auto", T0 + 60, 30_500, 30_000);
        let s = shapes(&db);
        let auto = s.iter().find(|t| t.origin == "chat.auto").unwrap();
        assert_eq!(auto.first_call_by_gap.len(), 1);
        assert_eq!(
            auto.first_call_by_gap[0].gap,
            "under 2 min after the last call"
        );
        assert!(auto.first_call.cache_hit_rate.unwrap() > 0.9);
    }

    #[test]
    fn failed_calls_other_origins_and_the_old_window_are_not_counted() {
        let db = Database::open_memory().unwrap();
        call(&db, "x", "compaction", T0, 9_000, 0);
        call(&db, "old", "chat", T0 - 86_400, 9_000, 0);
        let mut failed = TaskOutcome::now("f", 0, "m", "p", "tool_use");
        failed.origin = "chat".to_string();
        failed.recorded_at = T0;
        failed.input_tokens = Some(9_000);
        failed.success = false;
        db.with_conn(|c| insert(c, &failed)).unwrap();
        assert!(shapes(&db).is_empty());
    }
}
