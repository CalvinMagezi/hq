//! Remove a secret the owner pasted into chat from everything HQ stored about it.
//!
//! The caller names a message and how to find the secret inside it (never the secret itself), so the
//! raw value never enters a tool call, a log or a model turn. The span is cut out of the message and
//! the same text is cut out of every place a copy can live: the search index, fold summaries, saved
//! memories and the tool activity recorded on the thread. All writes share one transaction.
//!
//! Local storage and later turns come out clean. A provider that already received the request
//! keeps its own copy, which nothing here can recall, so the report always says to rotate the key.

use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

/// What replaces the secret wherever it is found.
pub const PLACEHOLDER: &str = "[REDACTED:secret]";
/// What replaces a whole message when the owner chose `full_message`.
pub const REMOVED_MESSAGE: &str = "[message removed: it held a secret]";
/// A found value shorter than this is only cut from the message itself: a short string would
/// corrupt unrelated text in folds and memories.
pub const MIN_PROPAGATE_LEN: usize = 8;
/// Shortest id prefix the LIKE fallback accepts, counted after wildcards are stripped.
const MIN_ID_PREFIX_LEN: usize = 8;
/// Longest prefix or suffix accepted, so the selector stays a hint and not a way to send a secret.
pub const MAX_ANCHOR_LEN: usize = 128;
/// The honest limit of this tool, repeated in every successful answer.
pub const ROTATION_REMINDER: &str = "Local storage and future turns are clean. The request that carried this \
     secret already reached the model provider, and its logs cannot be recalled from here. Rotate the key.";

/// How to find the secret inside the message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selector {
    /// Every credential-shaped piece of the message.
    Auto,
    /// The whole message is replaced.
    FullMessage,
    /// A bounded span: optionally one line, optionally between a prefix and a suffix.
    Span {
        line_index: Option<usize>,
        prefix: Option<String>,
        suffix: Option<String>,
    },
}

/// How many records of each kind were changed. Counts only, never text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ScrubReport {
    pub messages: usize,
    /// Rows of the message search index rewritten (one per changed message).
    pub search_rows: usize,
    pub folds: usize,
    pub memories: usize,
    /// Recorded tool calls and tool errors on the thread.
    pub tool_logs: usize,
    pub reminder: &'static str,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ScrubError {
    MessageNotFound,
    NothingFound,
    BadSelector(String),
    Storage(String),
}

impl std::fmt::Display for ScrubError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MessageNotFound => f.write_str("no message with that id"),
            Self::NothingFound => f.write_str(
                "no credential-shaped text found in that message; use mode selector or full_message",
            ),
            Self::BadSelector(m) => f.write_str(m),
            Self::Storage(m) => write!(f, "storage error: {m}"),
        }
    }
}

impl std::error::Error for ScrubError {}

impl From<rusqlite::Error> for ScrubError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Storage(e.to_string())
    }
}

struct Target {
    message_id: String,
    thread_id: String,
    content: String,
    /// Off-the-record messages are not in the search index, so they add no search row.
    indexed: bool,
}

/// Cut the secret named by `selector` out of `message_id` and out of every copy of it.
pub fn scrub_secret(
    conn: &Connection,
    message_id: &str,
    selector: &Selector,
) -> Result<ScrubReport, ScrubError> {
    let target = find_message(conn, message_id)?.ok_or(ScrubError::MessageNotFound)?;
    let (new_content, literals) = plan(&target.content, selector)?;

    let secure_delete: i64 = conn
        .query_row("PRAGMA secure_delete", [], |r| r.get(0))
        .unwrap_or(0);
    let _ = conn.execute_batch("PRAGMA secure_delete = ON");
    let outcome = apply(conn, &target, &new_content, &literals);
    let _ = conn.execute_batch(&format!("PRAGMA secure_delete = {secure_delete}"));
    let report = outcome?;
    // Best effort: old pages can linger in the write-ahead log until it is folded back.
    let _ = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
    Ok(report)
}

/// The chat a message belongs to, found the same way the scrub finds it (full id or unique prefix).
pub fn message_thread_id(
    conn: &Connection,
    message_id: &str,
) -> Result<Option<String>, ScrubError> {
    Ok(find_message(conn, message_id)?.map(|t| t.thread_id))
}

fn find_message(conn: &Connection, id: &str) -> Result<Option<Target>, ScrubError> {
    let id = id.trim().trim_start_matches("m:");
    if id.is_empty() {
        return Ok(None);
    }
    let read = |r: &rusqlite::Row| {
        Ok(Target {
            message_id: r.get(0)?,
            thread_id: r.get(1)?,
            content: r.get(2)?,
            indexed: r.get::<_, i64>(3)? == 0,
        })
    };
    let exact = conn
        .query_row(
            "SELECT message_id, thread_id, content, off_record FROM chat_messages WHERE message_id = ?1",
            [id],
            read,
        )
        .optional()?;
    if exact.is_some() || id.len() < 8 {
        return Ok(exact);
    }
    let stripped = id.replace(['%', '_', '\\'], "");
    if stripped.len() < MIN_ID_PREFIX_LEN {
        return Ok(None);
    }
    let like = format!("{stripped}%");
    let mut stmt = conn.prepare(
        "SELECT message_id, thread_id, content, off_record FROM chat_messages WHERE message_id LIKE ?1 LIMIT 2",
    )?;
    let mut rows = stmt
        .query_map([like], read)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(if rows.len() == 1 { rows.pop() } else { None })
}

/// The message's new text and the values to cut out of every other place.
fn plan(content: &str, selector: &Selector) -> Result<(String, Vec<String>), ScrubError> {
    match selector {
        Selector::FullMessage => {
            let mut literals = hq_core::redact::credential_spans(content);
            let whole = content.trim();
            if whole.len() >= MIN_PROPAGATE_LEN {
                literals.push(whole.to_string());
            }
            Ok((REMOVED_MESSAGE.to_string(), finish(literals)))
        }
        Selector::Auto => {
            let literals = finish(hq_core::redact::credential_spans(content));
            if literals.is_empty() {
                return Err(ScrubError::NothingFound);
            }
            Ok((replace_all(content, &literals), literals))
        }
        Selector::Span {
            line_index,
            prefix,
            suffix,
        } => {
            let secret = select_span(content, *line_index, prefix.as_deref(), suffix.as_deref())?;
            let literals = vec![secret];
            Ok((replace_all(content, &literals), literals))
        }
    }
}

/// Longest first, so a value that contains another is cut whole.
fn finish(mut literals: Vec<String>) -> Vec<String> {
    literals.retain(|l| !l.is_empty());
    literals.sort_by_key(|l| std::cmp::Reverse(l.len()));
    literals.dedup();
    literals
}

fn replace_all(text: &str, literals: &[String]) -> String {
    literals.iter().fold(text.to_string(), |acc, l| {
        acc.replace(l.as_str(), PLACEHOLDER)
    })
}

fn select_span(
    content: &str,
    line_index: Option<usize>,
    prefix: Option<&str>,
    suffix: Option<&str>,
) -> Result<String, ScrubError> {
    let bad = |m: &str| ScrubError::BadSelector(m.to_string());
    for anchor in [prefix, suffix].into_iter().flatten() {
        if anchor.len() > MAX_ANCHOR_LEN {
            return Err(bad("prefix and suffix must be short"));
        }
        if hq_core::redact::looks_like_credential(anchor) {
            return Err(bad(
                "prefix and suffix must be the words around the secret, not the secret",
            ));
        }
    }
    if line_index.is_none() && prefix.is_none() && suffix.is_none() {
        return Err(bad("selector mode needs line_index, prefix or suffix"));
    }
    let scope = match line_index {
        Some(i) => content
            .lines()
            .nth(i)
            .ok_or_else(|| bad("line_index is past the end of the message"))?,
        None => content,
    };
    let start = match prefix {
        Some(p) => scope
            .find(p)
            .map(|at| at + p.len())
            .ok_or_else(|| bad("prefix not found"))?,
        None => 0,
    };
    let rest = &scope[start..];
    let rest = if suffix.is_none() && prefix.is_some() {
        rest.trim_start_matches([' ', '\t'])
    } else {
        rest
    };
    let len = match suffix {
        Some(s) => rest.find(s).ok_or_else(|| bad("suffix not found"))?,
        None if prefix.is_some() => rest.find(char::is_whitespace).unwrap_or(rest.len()),
        None => rest.len(),
    };
    let span = rest[..len].trim();
    if span.is_empty() {
        return Err(bad("the selected span is empty"));
    }
    Ok(span.to_string())
}

fn apply(
    conn: &Connection,
    target: &Target,
    new_content: &str,
    literals: &[String],
) -> Result<ScrubReport, ScrubError> {
    let tx = crate::write_tx::immediate(conn)?;
    let mut report = ScrubReport {
        reminder: ROTATION_REMINDER,
        ..ScrubReport::default()
    };
    // The update triggers keep `chat_fts` in step with the message text.
    tx.execute(
        "UPDATE chat_messages SET content = ?1 WHERE message_id = ?2",
        params![new_content, target.message_id],
    )?;
    report.messages = 1;
    report.search_rows = usize::from(target.indexed);

    for value in propagated(literals) {
        let (needles, replacement) = (variants(&value), PLACEHOLDER);
        for needle in &needles {
            let (changed, indexed) = scrub_thread_messages(&tx, target, needle, replacement)?;
            report.messages += changed;
            report.search_rows += indexed;
            report.folds += scrub_folds(&tx, &target.thread_id, needle)?;
            report.memories += scrub_memories(&tx, needle)?;
            report.tool_logs += scrub_tool_logs(&tx, &target.thread_id, needle)?;
        }
    }
    tx.commit()?;
    Ok(report)
}

fn propagated(literals: &[String]) -> Vec<String> {
    literals
        .iter()
        .filter(|l| l.len() >= MIN_PROPAGATE_LEN)
        .cloned()
        .collect()
}

/// The value as written, and as JSON escapes it (recorded tool calls are JSON).
fn variants(value: &str) -> Vec<String> {
    let json = serde_json::to_string(value).unwrap_or_default();
    let escaped = json.trim_matches('"').to_string();
    if escaped.is_empty() || escaped == value {
        vec![value.to_string()]
    } else {
        vec![value.to_string(), escaped]
    }
}

/// Other messages of the thread that repeat it (a reply that echoed the key) and the tool calls
/// recorded in `meta`.
fn scrub_thread_messages(
    tx: &Connection,
    target: &Target,
    needle: &str,
    replacement: &str,
) -> Result<(usize, usize), ScrubError> {
    let indexed: usize = tx.query_row(
        "SELECT count(*) FROM chat_messages \
         WHERE thread_id = ?1 AND message_id <> ?2 AND off_record = 0 AND instr(content, ?3) > 0",
        params![target.thread_id, target.message_id, needle],
        |r| r.get(0),
    )?;
    let echoes = tx.execute(
        "UPDATE chat_messages SET content = replace(content, ?1, ?2) \
         WHERE thread_id = ?3 AND message_id <> ?4 AND instr(content, ?1) > 0",
        params![needle, replacement, target.thread_id, target.message_id],
    )?;
    Ok((echoes, indexed))
}

fn scrub_tool_logs(tx: &Connection, thread_id: &str, needle: &str) -> Result<usize, ScrubError> {
    let metas = tx.execute(
        "UPDATE chat_messages SET meta = replace(meta, ?1, ?2) \
         WHERE thread_id = ?3 AND meta IS NOT NULL AND instr(meta, ?1) > 0",
        params![needle, PLACEHOLDER, thread_id],
    )?;
    let errors = tx.execute(
        "UPDATE tool_usage SET error_msg = replace(error_msg, ?1, ?2) \
         WHERE error_msg IS NOT NULL AND instr(error_msg, ?1) > 0",
        params![needle, PLACEHOLDER],
    )?;
    Ok(metas + errors)
}

fn scrub_folds(tx: &Connection, thread_id: &str, needle: &str) -> Result<usize, ScrubError> {
    let ids: Vec<(String, i64)> = {
        let mut stmt = tx.prepare(
            "SELECT id, rowid FROM thread_folds WHERE thread_id = ?1 AND instr(summary, ?2) > 0",
        )?;
        stmt.query_map(params![thread_id, needle], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    for (id, rowid) in &ids {
        tx.execute(
            "UPDATE thread_folds SET summary = replace(summary, ?1, ?2) WHERE id = ?3",
            params![needle, PLACEHOLDER, id],
        )?;
        // No update trigger on the fold index, and the stored vector was made from the old text.
        tx.execute("DELETE FROM fold_fts WHERE rowid = ?1", [rowid])?;
        tx.execute(
            "INSERT OR REPLACE INTO fold_fts (rowid, fold_id, thread_id, summary) \
             SELECT rowid, id, thread_id, summary FROM thread_folds WHERE id = ?1",
            [id],
        )?;
        tx.execute(
            "DELETE FROM thread_fold_embeddings WHERE fold_id = ?1",
            [id],
        )?;
    }
    Ok(ids.len())
}

fn scrub_memories(tx: &Connection, needle: &str) -> Result<usize, ScrubError> {
    let ids: Vec<i64> = {
        let mut stmt = tx.prepare(
            "SELECT id FROM memories WHERE instr(content, ?1) > 0 OR instr(raw_text, ?1) > 0 \
             OR instr(summary, ?1) > 0 OR instr(entities, ?1) > 0 OR instr(topics, ?1) > 0 \
             OR instr(COALESCE(delta_summary, ''), ?1) > 0",
        )?;
        stmt.query_map([needle], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?
    };
    for id in &ids {
        tx.execute(
            "UPDATE memories SET content = replace(content, ?1, ?2), raw_text = replace(raw_text, ?1, ?2), \
             summary = replace(summary, ?1, ?2), entities = replace(entities, ?1, ?2), \
             topics = replace(topics, ?1, ?2), delta_summary = replace(delta_summary, ?1, ?2) \
             WHERE id = ?3",
            params![needle, PLACEHOLDER, id],
        )?;
        tx.execute("DELETE FROM memories_fts WHERE rowid = ?1", [id])?;
        tx.execute(
            "INSERT OR REPLACE INTO memories_fts (rowid, summary, entities, topics) \
             SELECT id, COALESCE(NULLIF(summary, ''), content, ''), entities, topics \
             FROM memories WHERE id = ?1",
            [id],
        )?;
        tx.execute("DELETE FROM memory_embeddings WHERE memory_id = ?1", [id])?;
    }
    Ok(ids.len())
}
