//! Tiny-model shadow runs: what a small head on this machine would have answered beside a call
//! that already has an answer, and whether the two matched. Nothing here lets a head act; the
//! rows only measure it (`hq tiny report`). A label row keeps the input's embedding, never its
//! text, so a head can be fitted and scored on what the reference call said.

use anyhow::Result;
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use rusqlite::{Connection, OptionalExtension, params};

/// A head answer at or above this confidence counts as a confident one in the report.
pub const CONFIDENT: f64 = 0.8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The reference answer is one of a few labels.
    Label,
    /// The reference answer is a short text; only its overlap with the head's text is kept.
    Text,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Kind::Label => "label",
            Kind::Text => "text",
        }
    }
}

/// One shadow run to store.
#[derive(Debug, Clone)]
pub struct NewRun<'a> {
    pub site: &'a str,
    pub input_hash: &'a str,
    pub kind: Kind,
    pub reference: Option<&'a str>,
    /// What the head answered; `None` when it abstained (label sites).
    pub head: Option<&'a str>,
    pub head_confidence: Option<f64>,
    pub agreed: Option<bool>,
    pub overlap: Option<f64>,
    pub embedding: Option<&'a [f32]>,
    pub head_micros: i64,
}

fn fmt(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn encode(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn decode(b: &[u8]) -> Vec<f32> {
    b.as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect()
}

/// Whether this input was already seen at this site. One input counts once, so a retried call
/// does not weigh twice.
pub fn seen(conn: &Connection, site: &str, input_hash: &str) -> Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM tiny_shadow_runs WHERE site = ?1 AND input_hash = ?2",
            params![site, input_hash],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// Stores a run. Returns whether a row was added (false when the input was already stored).
pub fn insert(conn: &Connection, run: &NewRun<'_>) -> Result<bool> {
    let abstained = run.kind == Kind::Label && run.head.is_none();
    let added = conn.execute(
        "INSERT OR IGNORE INTO tiny_shadow_runs
           (site, at, input_hash, kind, reference, head, head_confidence, abstained, agreed,
            overlap, embedding, head_micros)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            run.site,
            fmt(Utc::now()),
            run.input_hash,
            run.kind.as_str(),
            run.reference,
            run.head,
            run.head_confidence,
            i64::from(abstained),
            run.agreed.map(i64::from),
            run.overlap,
            run.embedding.map(encode),
            run.head_micros,
        ],
    )?;
    Ok(added > 0)
}

/// A past input and what the reference call said about it.
#[derive(Debug, Clone, PartialEq)]
pub struct Example {
    pub label: String,
    pub embedding: Vec<f32>,
}

/// The newest `limit` label examples at a site, newest first.
pub fn examples(conn: &Connection, site: &str, limit: usize) -> Result<Vec<Example>> {
    let mut stmt = conn.prepare(
        "SELECT reference, embedding FROM tiny_shadow_runs
         WHERE site = ?1 AND kind = 'label' AND reference IS NOT NULL AND embedding IS NOT NULL
         ORDER BY id DESC LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![site, limit as i64], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (label, blob) = row?;
        out.push(Example {
            label,
            embedding: decode(&blob),
        });
    }
    Ok(out)
}

/// What the shadow runs at one site add up to.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SiteStats {
    pub runs: i64,
    /// Label runs where the head had no answer (too few examples, or nothing near).
    pub abstained: i64,
    /// Runs where the head's answer matched the reference.
    pub agreed: i64,
    /// Answers at or above [`CONFIDENT`], and how many of them matched.
    pub confident: i64,
    pub confident_agreed: i64,
    /// Answers naming the guarded label, and how many of them matched. A head that wrongly says
    /// "skip" loses something, so these are held to a stricter bar than the rest.
    pub guarded: i64,
    pub guarded_agreed: i64,
    /// The share of label runs the commonest reference label has: the score of always guessing it.
    pub baseline: f64,
    /// Mean word overlap of the head's text with the reference text, for a text site.
    pub mean_overlap: Option<f64>,
    pub mean_head_micros: f64,
}

impl SiteStats {
    /// Runs where the head gave an answer: not an abstention.
    pub fn answered(&self) -> i64 {
        self.runs - self.abstained
    }
}

/// Totals for a site over the last `days` days. `guarded` names the label whose answers are
/// counted separately.
pub fn stats(conn: &Connection, site: &str, days: u32, guarded: Option<&str>) -> Result<SiteStats> {
    let since = fmt(Utc::now() - Duration::days(i64::from(days)));
    let mut s = conn.query_row(
        "SELECT COUNT(*),
                COALESCE(SUM(abstained), 0),
                COALESCE(SUM(agreed = 1), 0),
                COALESCE(SUM(abstained = 0 AND head_confidence >= ?3), 0),
                COALESCE(SUM(abstained = 0 AND head_confidence >= ?3 AND agreed = 1), 0),
                COALESCE(SUM(head IS NOT NULL AND head = ?4), 0),
                COALESCE(SUM(head IS NOT NULL AND head = ?4 AND agreed = 1), 0),
                AVG(overlap),
                COALESCE(AVG(head_micros), 0)
         FROM tiny_shadow_runs WHERE site = ?1 AND at >= ?2",
        params![site, since, CONFIDENT, guarded],
        |r| {
            Ok(SiteStats {
                runs: r.get(0)?,
                abstained: r.get(1)?,
                agreed: r.get(2)?,
                confident: r.get(3)?,
                confident_agreed: r.get(4)?,
                guarded: r.get(5)?,
                guarded_agreed: r.get(6)?,
                baseline: 0.0,
                mean_overlap: r.get(7)?,
                mean_head_micros: r.get(8)?,
            })
        },
    )?;
    let (max, sum): (Option<i64>, Option<i64>) = conn.query_row(
        "SELECT MAX(c), SUM(c) FROM (
             SELECT COUNT(*) AS c FROM tiny_shadow_runs
             WHERE site = ?1 AND at >= ?2 AND kind = 'label' AND reference IS NOT NULL
             GROUP BY reference)",
        params![site, since],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if let (Some(max), Some(sum)) = (max, sum)
        && sum > 0
    {
        s.baseline = max as f64 / sum as f64;
    }
    Ok(s)
}

/// One chat message as the needs-owner site reads it. Off-the-record messages are never read.
#[derive(Debug, Clone, PartialEq)]
pub struct ChatLine {
    /// The owner typed it (not HQ, and not an MCP client asking a question).
    pub from_owner: bool,
    /// HQ wrote it without being asked: a helper notice or a turn it ran to steer one, where
    /// "does this need the owner" is a real question.
    pub on_its_own: bool,
    pub content: String,
    pub at: DateTime<Utc>,
}

/// A thread's messages since `since`, oldest first.
pub fn chat_lines(
    conn: &Connection,
    thread_id: &str,
    since: DateTime<Utc>,
) -> Result<Vec<ChatLine>> {
    let mut stmt = conn.prepare(
        "SELECT role, content, created_at,
                CASE WHEN json_valid(meta) THEN
                    role = 'assistant' AND json_type(meta, '$.driver') = 'object'
                    AND COALESCE(json_extract(meta, '$.for_owner'), 0) = 0
                    AND COALESCE(json_extract(meta, '$.driver.mode'), '') <> 'routine'
                END,
                CASE WHEN json_valid(meta) THEN json_extract(meta, '$.source.kind') END
         FROM chat_messages
         WHERE thread_id = ?1 AND role IN ('user', 'assistant') AND created_at >= ?2
               AND COALESCE(off_record, 0) = 0
         ORDER BY created_at, rowid",
    )?;
    let rows = stmt.query_map(params![thread_id, since.to_rfc3339()], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<bool>>(3)?,
            r.get::<_, Option<String>>(4)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (role, content, at, on_its_own, source) = row?;
        let Ok(at) = DateTime::parse_from_rfc3339(&at) else {
            continue;
        };
        out.push(ChatLine {
            from_owner: role == "user" && source.as_deref() != Some("mcp"),
            on_its_own: on_its_own.unwrap_or(false),
            content,
            at: at.with_timezone(&Utc),
        });
    }
    Ok(out)
}

/// Deletes runs older than `days` days. Returns how many went.
pub fn prune(conn: &Connection, days: u32) -> Result<usize> {
    let cutoff = fmt(Utc::now() - Duration::days(i64::from(days)));
    Ok(conn.execute(
        "DELETE FROM tiny_shadow_runs WHERE at < ?1",
        params![cutoff],
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;

    fn run<'a>(
        site: &'a str,
        hash: &'a str,
        reference: &'a str,
        head: Option<&'a str>,
    ) -> NewRun<'a> {
        NewRun {
            site,
            input_hash: hash,
            kind: Kind::Label,
            reference: Some(reference),
            head,
            head_confidence: head.map(|_| 0.9),
            agreed: head.map(|h| h == reference),
            overlap: None,
            embedding: Some(&[0.5, -0.25, 1.0]),
            head_micros: 40,
        }
    }

    #[test]
    fn an_input_counts_once_and_its_embedding_round_trips() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            assert!(!seen(c, "memory_turn", "aa")?);
            assert!(insert(c, &run("memory_turn", "aa", "keep", None))?);
            assert!(seen(c, "memory_turn", "aa")?);
            assert!(!insert(c, &run("memory_turn", "aa", "skip", None))?);
            let ex = examples(c, "memory_turn", 10)?;
            assert_eq!(
                ex,
                vec![Example {
                    label: "keep".into(),
                    embedding: vec![0.5, -0.25, 1.0]
                }]
            );
            // The same hash at another site is a different input.
            assert!(insert(c, &run("chat_title", "aa", "x", None))?);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn stats_count_agreement_abstentions_and_the_guarded_label() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            insert(c, &run("s", "1", "keep", None))?;
            insert(c, &run("s", "2", "keep", Some("keep")))?;
            insert(c, &run("s", "3", "keep", Some("skip")))?;
            insert(c, &run("s", "4", "skip", Some("skip")))?;
            insert(c, &run("s", "5", "keep", Some("keep")))?;
            let st = stats(c, "s", 7, Some("skip"))?;
            assert_eq!(st.runs, 5);
            assert_eq!(st.abstained, 1);
            assert_eq!(st.answered(), 4);
            assert_eq!(st.agreed, 3);
            assert_eq!(st.confident, 4);
            assert_eq!(st.guarded, 2);
            assert_eq!(st.guarded_agreed, 1);
            assert!((st.baseline - 0.8).abs() < 1e-9, "four of five say keep");
            assert_eq!(stats(c, "other", 7, None)?, SiteStats::default());
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn prune_drops_only_old_runs() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            insert(c, &run("s", "1", "keep", None))?;
            insert(c, &run("s", "2", "keep", None))?;
            c.execute(
                "UPDATE tiny_shadow_runs SET at = '2020-01-01T00:00:00Z' WHERE input_hash = '1'",
                [],
            )?;
            assert_eq!(prune(c, 42)?, 1);
            assert!(!seen(c, "s", "1")?);
            assert!(seen(c, "s", "2")?);
            Ok(())
        })
        .unwrap();
    }
}
