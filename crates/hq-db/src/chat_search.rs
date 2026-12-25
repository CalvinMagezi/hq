//! Search over chat history: messages by keyword, fold summaries by keyword and by meaning
//! (`docs/plans/context-fold.md`). Backs `session_search` and `history_restore`.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::chat::ChatMessage;
use crate::search::{
    bytes_to_embedding, cosine_similarity, embedding_to_bytes, sanitize_fts_query,
    sanitize_fts_query_any,
};
use crate::thread_folds::{self, Fold};

/// A kind of message a search can be narrowed to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Has {
    /// Sent with files attached, or a reply that made files.
    Files,
    /// Holds a web address.
    Links,
}

impl Has {
    /// The word a client sends: `files` or `links`.
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "files" => Some(Self::Files),
            "links" => Some(Self::Links),
            _ => None,
        }
    }

    fn word(self) -> &'static str {
        match self {
            Self::Files => "files",
            Self::Links => "links",
        }
    }
}

/// Filters shared by both kinds of hit.
#[derive(Debug, Clone, Default)]
pub struct Filters {
    pub thread_id: Option<String>,
    pub role: Option<String>,
    pub after: Option<String>,
    pub before: Option<String>,
    /// Only messages recorded via this place (`web`, `android`, `telegram`, ...). A message from
    /// before `recorded_via` existed counts as its chat's platform.
    pub platform: Option<String>,
    /// Messages only: keep those with files or links.
    pub has: Option<Has>,
    /// Look in chats the owner marked Private too. Off unless the caller proved the app lock was
    /// opened: the model's own search never sets it, and the web sets it only for an unlocked app.
    pub include_private: bool,
    /// Only chats on this platform (`web` is the owner's own chats, including the main thread
    /// whichever app wrote into it). Unlike `platform`, this looks at the chat, not at where each
    /// message was written, so a phone or Telegram message in the main thread is still found.
    pub thread_platform: Option<String>,
    /// Search as the owner types: the last word may be unfinished (a prefix), and recent messages
    /// rank a little above old ones of the same relevance. Off for the model's own search.
    pub as_you_type: bool,
    /// Only messages filed in this topic (`docs/TOPICS_CONTRACT.md`).
    pub topic_id: Option<String>,
    /// Only messages filed in some topic, for the Topics screen's own search.
    pub in_topics: bool,
    pub limit: i64,
}

/// A message that matched, with the block that now stands for it in the model's view, if any.
#[derive(Debug, Clone, Serialize)]
pub struct MessageHit {
    #[serde(flatten)]
    pub message: ChatMessage,
    pub message_ref: String,
    /// Where the message was written: its `recorded_via`, or its chat's platform for older rows.
    pub recorded_via: String,
    /// The active block whose range holds this message (`f:...`), when it has been folded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folded_into: Option<String>,
}

/// A fold summary that matched.
#[derive(Debug, Clone, Serialize)]
pub struct FoldHit {
    pub fold_ref: String,
    pub thread_id: String,
    pub tier: i64,
    pub message_count: i64,
    pub summary: String,
    /// `keyword` or `meaning`.
    pub matched_by: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub similarity: Option<f32>,
}

/// A search's messages, and whether they matched only some of the words typed.
#[derive(Debug, Clone, Default)]
pub struct MessageSearch {
    pub hits: Vec<MessageHit>,
    /// True when no message held every word, so the hits hold some of them.
    pub partial: bool,
}

/// Fewer hits than this from the exact words, while typing, and the last word is tried as a prefix.
const WIDEN_UNDER: usize = 5;
/// While typing, this many times the wanted hits are read, so recency can lift a newer message.
const POOL_FACTOR: i64 = 4;
const POOL_MAX: i64 = 200;
/// How much a message from today may outrank an older one of the same relevance, as a share of the
/// best match's relevance, and the days after which that lift halves.
const RECENCY_LIFT: f64 = 0.35;
const RECENCY_HALF_LIFE_DAYS: f64 = 120.0;

/// Messages matching `query`, best first. All terms must match; when none do, any term may.
pub fn search_messages(conn: &Connection, query: &str, f: &Filters) -> Result<Vec<MessageHit>> {
    Ok(search_messages_with_kind(conn, query, f)?.hits)
}

/// [`search_messages`], also saying whether the hits are partial matches.
pub fn search_messages_with_kind(
    conn: &Connection,
    query: &str,
    f: &Filters,
) -> Result<MessageSearch> {
    let wanted = f.limit.clamp(1, 100);
    let pool = if f.as_you_type {
        (wanted * POOL_FACTOR).min(POOL_MAX)
    } else {
        wanted
    };
    let mut partial = false;
    let mut rows = run_message_query(conn, &sanitize_fts_query(query), f, pool)?;
    if f.as_you_type && rows.len() < WIDEN_UNDER {
        let prefixed = run_message_query(conn, &fts_all_last_prefix(query, " "), f, pool)?;
        if prefixed.len() > rows.len() {
            rows = prefixed;
        }
    }
    if rows.is_empty() {
        let any = if f.as_you_type {
            fts_all_last_prefix(query, " OR ")
        } else {
            sanitize_fts_query_any(query)
        };
        rows = run_message_query(conn, &any, f, pool)?;
        partial = !rows.is_empty() && terms_in(query) > 1;
    }
    if f.as_you_type {
        blend_recency(&mut rows);
    }
    rows.truncate(wanted as usize);
    let mut folds = FoldCover::default();
    let mut hits = Vec::with_capacity(rows.len());
    for row in rows {
        let mut hit = row.hit;
        hit.folded_into = folds.covering(conn, &hit.message, row.rowid)?;
        hits.push(hit);
    }
    Ok(MessageSearch { hits, partial })
}

fn terms_in(query: &str) -> usize {
    crate::chat_snippet::terms(query).len()
}

/// Every word quoted and the last one a prefix (`"bus" "mba"*`), joined by `joiner`.
fn fts_all_last_prefix(query: &str, joiner: &str) -> String {
    let words: Vec<&str> = query
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|t| !t.is_empty())
        .collect();
    let last = words.len().saturating_sub(1);
    words
        .iter()
        .enumerate()
        .map(|(i, w)| {
            // A one-letter prefix would match half the chat.
            if i == last && w.chars().count() >= 2 {
                format!("\"{w}\"*")
            } else {
                format!("\"{w}\"")
            }
        })
        .collect::<Vec<_>>()
        .join(joiner)
}

/// A row read from the index, with what ranking needs and a hit does not carry.
struct Row {
    hit: MessageHit,
    rowid: i64,
    /// FTS5's `bm25`: lower (more negative) is a better match.
    bm25: f64,
}

/// Re-orders by relevance plus a lift for recent messages. Relevance is each row's share of the
/// best row's, so the lift is the same size whether the words are rare or common.
fn blend_recency(rows: &mut [Row]) {
    let now = chrono::Utc::now();
    let best = rows.iter().map(|r| -r.bm25).fold(0.0_f64, f64::max);
    let score = |r: &Row| {
        let relevance = if best > 0.0 { -r.bm25 / best } else { 1.0 };
        let age_days = chrono::DateTime::parse_from_rfc3339(&r.hit.message.created_at)
            .map(|t| (now - t.with_timezone(&chrono::Utc)).num_seconds() as f64 / 86_400.0)
            .unwrap_or(f64::MAX);
        let lift = if age_days.is_finite() {
            RECENCY_LIFT * 0.5_f64.powf(age_days.max(0.0) / RECENCY_HALF_LIFE_DAYS)
        } else {
            0.0
        };
        relevance + lift
    };
    rows.sort_by(|a, b| {
        score(b)
            .partial_cmp(&score(a))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
}

/// The conditions both the hit query and the per-topic count share, as parameters `?1` to `?12`.
/// The last line leaves out HQ's own "Tidied N messages" notices: housekeeping that names topics
/// and messages, so it matches many searches and answers none.
const MESSAGE_WHERE: &str = "WHERE chat_fts MATCH ?1
            AND m.off_record = 0
            AND (?7 IS NULL OR COALESCE(m.recorded_via, th.platform) = ?7)
            AND (?10 IS NULL OR th.platform = ?10)
            AND (?2 IS NOT NULL OR th.thread_type NOT IN ('machine', 'stream'))
            AND (?8 IS NULL
                 OR (?8 = 'files' AND (instr(m.content, '<hq-attachments>') > 0
                                       OR instr(COALESCE(m.meta, ''), '\"files\"') > 0))
                 OR (?8 = 'links' AND (instr(m.content, 'http://') > 0
                                       OR instr(m.content, 'https://') > 0)))
            AND (?2 IS NULL OR m.thread_id = ?2)
            AND (?3 IS NULL OR m.role = ?3)
            AND (?4 IS NULL OR m.created_at > ?4)
            AND (?5 IS NULL OR m.created_at < ?5)
            AND (?9 OR th.private = 0)
            AND (?11 IS NULL OR m.message_id IN (SELECT message_id FROM topic_messages WHERE topic_id = ?11))
            AND (NOT ?12 OR EXISTS (SELECT 1 FROM topic_messages filed WHERE filed.message_id = m.message_id))
            AND NOT (CASE WHEN json_valid(m.meta) THEN COALESCE(json_extract(m.meta, '$.notice.kind'), '') = 'tidy' ELSE 0 END)";

fn run_message_query(conn: &Connection, fts: &str, f: &Filters, pool: i64) -> Result<Vec<Row>> {
    if fts.is_empty() {
        return Ok(Vec::new());
    }
    let sql = format!(
        "SELECT m.message_id, m.thread_id, m.role, m.content, m.created_at,
                COALESCE(m.recorded_via, th.platform), m.rowid, bm25(chat_fts)
           FROM chat_fts
           JOIN chat_messages m ON m.message_id = chat_fts.message_id
           JOIN chat_threads th ON th.thread_id = m.thread_id
          {MESSAGE_WHERE}
          ORDER BY bm25(chat_fts)
          LIMIT ?6"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(
        params![
            fts,
            f.thread_id,
            f.role,
            f.after,
            f.before,
            pool,
            f.platform,
            f.has.map(Has::word),
            f.include_private,
            f.thread_platform,
            f.topic_id,
            f.in_topics
        ],
        |row| {
            let message = ChatMessage {
                message_id: row.get(0)?,
                thread_id: row.get(1)?,
                role: row.get(2)?,
                content: row.get(3)?,
                created_at: row.get(4)?,
            };
            Ok(Row {
                hit: MessageHit {
                    message_ref: thread_folds::message_ref(&message.message_id),
                    recorded_via: row.get(5)?,
                    message,
                    folded_into: None,
                },
                rowid: row.get(6)?,
                bm25: row.get(7)?,
            })
        },
    )?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(Into::into)
}

/// How many matching messages each topic holds, most first, for the topics result group. The same
/// words are tried as in [`search_messages_with_kind`]: exact, then (while typing) the last word as
/// a prefix, then any word.
pub fn topic_match_counts(
    conn: &Connection,
    query: &str,
    f: &Filters,
) -> Result<Vec<(String, i64)>> {
    let mut tries = vec![sanitize_fts_query(query)];
    if f.as_you_type {
        tries.push(fts_all_last_prefix(query, " "));
        tries.push(fts_all_last_prefix(query, " OR "));
    } else {
        tries.push(sanitize_fts_query_any(query));
    }
    let sql = format!(
        "SELECT tm.topic_id, COUNT(*)
           FROM chat_fts
           JOIN chat_messages m ON m.message_id = chat_fts.message_id
           JOIN chat_threads th ON th.thread_id = m.thread_id
           JOIN topic_messages tm ON tm.message_id = m.message_id
          {MESSAGE_WHERE}
          GROUP BY tm.topic_id
          ORDER BY COUNT(*) DESC, tm.topic_id
          LIMIT ?6"
    );
    for fts in tries.into_iter().filter(|t| !t.is_empty()) {
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(
                params![
                    fts,
                    f.thread_id,
                    f.role,
                    f.after,
                    f.before,
                    TOPIC_COUNT_LIMIT,
                    f.platform,
                    f.has.map(Has::word),
                    f.include_private,
                    f.thread_platform,
                    f.topic_id,
                    f.in_topics
                ],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if !rows.is_empty() {
            return Ok(rows);
        }
    }
    Ok(Vec::new())
}

/// Most topics a count is made for.
const TOPIC_COUNT_LIMIT: i64 = 30;

/// Which active block holds a message, for many hits in the same chat: each chat's blocks and
/// their end positions are read once, and a hit is placed by comparing positions in memory.
#[derive(Default)]
struct FoldCover {
    chats: std::collections::HashMap<String, Vec<(Fold, Option<Span>)>>,
}

/// `(created_at, rowid)` of a block's first and last message, the order messages are kept in.
type Span = ((String, i64), (String, i64));

impl FoldCover {
    fn covering(
        &mut self,
        conn: &Connection,
        message: &ChatMessage,
        rowid: i64,
    ) -> Result<Option<String>> {
        if !self.chats.contains_key(&message.thread_id) {
            let mut blocks = Vec::new();
            for block in thread_folds::active(conn, &message.thread_id)? {
                let span = block_span(conn, &block)?;
                blocks.push((block, span));
            }
            self.chats.insert(message.thread_id.clone(), blocks);
        }
        let at = (message.created_at.clone(), rowid);
        Ok(self.chats[&message.thread_id]
            .iter()
            .find(|(_, span)| matches!(span, Some((first, last)) if &at >= first && &at <= last))
            .map(|(block, _)| block.short_ref()))
    }
}

/// Where a block starts and ends; `None` when either end message is gone (a rewind), which means
/// the block covers nothing.
fn block_span(conn: &Connection, block: &Fold) -> Result<Option<Span>> {
    let position = |id: &str| -> Result<Option<(String, i64)>> {
        Ok(conn
            .query_row(
                "SELECT created_at, rowid FROM chat_messages WHERE message_id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    };
    Ok(
        match (
            position(&block.first_msg_id)?,
            position(&block.last_msg_id)?,
        ) {
            (Some(first), Some(last)) => Some((first, last)),
            _ => None,
        },
    )
}

/// The active block whose range holds `message`, if it has been folded.
pub fn covering_fold(conn: &Connection, message: &ChatMessage) -> Result<Option<Fold>> {
    let blocks = thread_folds::active(conn, &message.thread_id)?;
    for block in blocks {
        let covered: bool = conn.query_row(
            "SELECT EXISTS (
                SELECT 1 FROM chat_messages a, chat_messages b, chat_messages m
                 WHERE a.message_id = ?1 AND b.message_id = ?2 AND m.message_id = ?3
                   AND (m.created_at, m.rowid) >= (a.created_at, a.rowid)
                   AND (m.created_at, m.rowid) <= (b.created_at, b.rowid))",
            params![block.first_msg_id, block.last_msg_id, message.message_id],
            |row| row.get(0),
        )?;
        if covered {
            return Ok(Some(block));
        }
    }
    Ok(None)
}

/// Fold summaries matching `query` by keyword, best first. Superseded blocks are included: their
/// refs still restore, and an older, more detailed summary can hold the exact value.
pub fn search_folds(conn: &Connection, query: &str, f: &Filters) -> Result<Vec<FoldHit>> {
    let mut hits = run_fold_query(conn, &sanitize_fts_query(query), f)?;
    if f.as_you_type && hits.len() < WIDEN_UNDER {
        let prefixed = run_fold_query(conn, &fts_all_last_prefix(query, " "), f)?;
        if prefixed.len() > hits.len() {
            hits = prefixed;
        }
    }
    if hits.is_empty() {
        let any = if f.as_you_type {
            fts_all_last_prefix(query, " OR ")
        } else {
            sanitize_fts_query_any(query)
        };
        hits = run_fold_query(conn, &any, f)?;
    }
    Ok(hits)
}

fn run_fold_query(conn: &Connection, fts: &str, f: &Filters) -> Result<Vec<FoldHit>> {
    if fts.is_empty() {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare(
        "SELECT t.id, t.thread_id, t.tier, t.message_count, t.summary
           FROM fold_fts
           JOIN thread_folds t ON t.id = fold_fts.fold_id
           JOIN chat_threads th ON th.thread_id = t.thread_id
          WHERE fold_fts MATCH ?1 AND (?2 IS NULL OR t.thread_id = ?2)
            AND (?4 IS NULL OR th.platform = ?4)
            AND (?2 IS NOT NULL OR th.thread_type NOT IN ('machine', 'stream'))
            AND (?5 OR th.private = 0)
            AND (?6 IS NULL OR th.platform = ?6)
          ORDER BY bm25(fold_fts)
          LIMIT ?3",
    )?;
    let rows = stmt.query_map(
        params![
            fts,
            f.thread_id,
            f.limit.clamp(1, 20),
            f.platform,
            f.include_private,
            f.thread_platform
        ],
        |row| {
            let id: String = row.get(0)?;
            Ok(FoldHit {
                fold_ref: format!("f:{}", thread_folds::short(&id)),
                thread_id: row.get(1)?,
                tier: row.get(2)?,
                message_count: row.get(3)?,
                summary: row.get(4)?,
                matched_by: "keyword",
                similarity: None,
            })
        },
    )?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(Into::into)
}

/// Stores a fold summary's embedding. Replaces an earlier one for the same block.
pub fn store_fold_embedding(
    conn: &Connection,
    fold: &Fold,
    model: &str,
    vector: &[f32],
) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO thread_fold_embeddings (fold_id, thread_id, model, vector)
         VALUES (?1, ?2, ?3, ?4)",
        params![fold.id, fold.thread_id, model, embedding_to_bytes(vector)],
    )?;
    Ok(())
}

/// Fold summaries closest in meaning to `query_vector`, from vectors made by `model` only.
/// Hits under `min_similarity` are left out.
pub fn search_folds_by_meaning(
    conn: &Connection,
    query_vector: &[f32],
    model: &str,
    f: &Filters,
    min_similarity: f32,
) -> Result<Vec<FoldHit>> {
    let mut stmt = conn.prepare(
        "SELECT t.id, t.thread_id, t.tier, t.message_count, t.summary, e.vector
           FROM thread_fold_embeddings e
           JOIN thread_folds t ON t.id = e.fold_id
           JOIN chat_threads th ON th.thread_id = t.thread_id
          WHERE e.model = ?1 AND (?2 IS NULL OR e.thread_id = ?2)
            AND (?2 IS NOT NULL OR th.thread_type NOT IN ('machine', 'stream'))
            AND (?3 OR th.private = 0)
            AND (?4 IS NULL OR th.platform = ?4)
          LIMIT 5000",
    )?;
    let mut hits: Vec<FoldHit> = stmt
        .query_map(
            params![model, f.thread_id, f.include_private, f.thread_platform],
            |row| {
                let id: String = row.get(0)?;
                let bytes: Vec<u8> = row.get(5)?;
                let similarity = cosine_similarity(query_vector, &bytes_to_embedding(&bytes));
                Ok(FoldHit {
                    fold_ref: format!("f:{}", thread_folds::short(&id)),
                    thread_id: row.get(1)?,
                    tier: row.get(2)?,
                    message_count: row.get(3)?,
                    summary: row.get(4)?,
                    matched_by: "meaning",
                    similarity: Some(similarity),
                })
            },
        )?
        .collect::<rusqlite::Result<_>>()?;
    hits.retain(|h| h.similarity.unwrap_or(0.0) >= min_similarity);
    hits.sort_by(|a, b| {
        b.similarity
            .partial_cmp(&a.similarity)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    hits.truncate(f.limit.clamp(1, 20) as usize);
    Ok(hits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::{add_message, create_thread, delete_messages_from};
    use crate::thread_folds::{NewFold, insert};

    fn setup() -> (Connection, String, Vec<String>) {
        let conn = crate::test_template::memory();
        let t = create_thread(&conn, "t", "user", "user").unwrap().thread_id;
        let texts = [
            ("user", "The school fees are UGX 1,350,000 this term"),
            ("assistant", "Noted, the fees are due on the 20th"),
            ("user", "Book the bus to Mbarara for Friday"),
            ("assistant", "Booked the morning bus"),
        ];
        let ids = texts
            .iter()
            .map(|(r, c)| add_message(&conn, &t, r, c).unwrap().message_id)
            .collect();
        (conn, t, ids)
    }

    fn filters() -> Filters {
        Filters {
            limit: 10,
            ..Default::default()
        }
    }

    #[test]
    fn an_off_the_record_message_is_never_found() {
        let (conn, t, _) = setup();
        crate::chat::add_message_marked(
            &conn,
            &t,
            "user",
            "between us, the clinic visit is on Tuesday",
            None,
            None,
            &crate::chat::Marks {
                off_record: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            search_messages(&conn, "clinic", &filters())
                .unwrap()
                .is_empty()
        );
        let indexed: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM chat_fts WHERE content LIKE '%clinic%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(indexed, 0, "not even in the index");
    }

    #[test]
    fn messages_are_found_by_word_and_by_stem() {
        let (conn, _, ids) = setup();
        let hits = search_messages(&conn, "fee", &filters()).unwrap();
        assert_eq!(hits.len(), 2, "porter stems fees to fee");
        let hits = search_messages(&conn, "bus Mbarara", &filters()).unwrap();
        assert_eq!(hits[0].message.message_id, ids[2]);
        assert!(
            search_messages(&conn, "AND OR (", &filters())
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn search_can_be_limited_to_one_platform() {
        let (conn, _, _) = setup();
        let tg = crate::chat::find_or_create_platform_thread(&conn, "telegram", "42", "Telegram")
            .unwrap();
        add_message(&conn, &tg.thread_id, "user", "The bus fare is UGX 30,000").unwrap();
        let all = search_messages(&conn, "bus", &filters()).unwrap();
        assert_eq!(all.len(), 3);
        let web = Filters {
            platform: Some("web".into()),
            ..filters()
        };
        assert_eq!(search_messages(&conn, "bus", &web).unwrap().len(), 2);
        let none = Filters {
            platform: Some("discord".into()),
            ..filters()
        };
        assert!(search_messages(&conn, "bus", &none).unwrap().is_empty());
    }

    fn typing() -> Filters {
        Filters {
            as_you_type: true,
            ..filters()
        }
    }

    #[test]
    fn the_owners_chats_include_messages_written_from_any_app_but_not_other_platforms() {
        let conn = crate::test_template::memory();
        let main = crate::chat::main_thread(&conn).unwrap().thread_id;
        for via in ["web", "android", "telegram", "discord", "desktop"] {
            crate::chat::add_message_via(
                &conn,
                &main,
                "user",
                &format!("school fees note from {via}"),
                None,
                Some(via),
            )
            .unwrap();
        }
        let guest =
            crate::chat::find_or_create_platform_thread(&conn, "telegram", "42", "Guest").unwrap();
        add_message(&conn, &guest.thread_id, "user", "school fees from a guest").unwrap();
        let owner = Filters {
            thread_platform: Some("web".into()),
            ..filters()
        };
        let hits = search_messages(&conn, "school fees", &owner).unwrap();
        assert_eq!(hits.len(), 5, "every app's message in the main chat");
        assert!(hits.iter().all(|h| h.message.thread_id == main));
        let via: std::collections::BTreeSet<_> =
            hits.iter().map(|h| h.recorded_via.as_str()).collect();
        assert_eq!(via.len(), 5);
        // Filtering on the message's own place is what used to drop all but the web ones.
        let by_message = Filters {
            platform: Some("web".into()),
            ..filters()
        };
        assert_eq!(
            search_messages(&conn, "school fees", &by_message)
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn while_typing_the_last_word_may_be_unfinished() {
        let (conn, _, ids) = setup();
        assert!(
            search_messages(&conn, "mba", &filters())
                .unwrap()
                .is_empty()
        );
        assert_eq!(search_messages(&conn, "mba", &typing()).unwrap().len(), 1);
        let hits = search_messages_with_kind(&conn, "bus mba", &typing()).unwrap();
        assert_eq!(hits.hits.len(), 1);
        assert_eq!(hits.hits[0].message.message_id, ids[2]);
        assert!(!hits.partial);
        // A finished word still finds what it did before.
        assert_eq!(search_messages(&conn, "fees", &typing()).unwrap().len(), 2);
        // One letter is not a prefix.
        assert!(search_messages(&conn, "b", &typing()).unwrap().is_empty());
    }

    #[test]
    fn a_search_with_some_of_the_words_says_so() {
        let (conn, _, _) = setup();
        let some = search_messages_with_kind(&conn, "bus helicopter", &typing()).unwrap();
        assert_eq!(some.hits.len(), 2);
        assert!(some.partial);
        let all = search_messages_with_kind(&conn, "bus morning", &typing()).unwrap();
        assert!(!all.partial);
        let one_word = search_messages_with_kind(&conn, "helicopter", &typing()).unwrap();
        assert!(one_word.hits.is_empty() && !one_word.partial);
    }

    #[test]
    fn while_typing_a_recent_message_outranks_an_old_one_of_the_same_relevance() {
        let (conn, t, _) = setup();
        let old = add_message(&conn, &t, "user", "Remember the maize price today")
            .unwrap()
            .message_id;
        let new = add_message(&conn, &t, "user", "Remember the maize price today")
            .unwrap()
            .message_id;
        let long_ago = (chrono::Utc::now() - chrono::Duration::days(400)).to_rfc3339();
        conn.execute(
            "UPDATE chat_messages SET created_at = ?1 WHERE message_id = ?2",
            params![long_ago, old],
        )
        .unwrap();
        let hits = search_messages(&conn, "maize price", &typing()).unwrap();
        assert_eq!(hits[0].message.message_id, new);
        assert_eq!(hits[1].message.message_id, old);
        // A far better match still beats a fresher, weaker one.
        let weak = add_message(
            &conn,
            &t,
            "user",
            "maize came up once in a long note about the farm and the weather and the roads",
        )
        .unwrap()
        .message_id;
        let hits = search_messages(&conn, "maize price", &typing()).unwrap();
        assert_ne!(hits[0].message.message_id, weak);
    }

    #[test]
    fn many_hits_in_one_chat_name_their_blocks_like_the_one_at_a_time_lookup() {
        let (conn, t, ids) = setup();
        let block = |first: &str, last: &str, summary: &str| {
            insert(
                &conn,
                &NewFold {
                    thread_id: &t,
                    tier: 1,
                    first_msg_id: first,
                    last_msg_id: last,
                    message_count: 2,
                    summary,
                    source_tokens: 40,
                    summary_tokens: 12,
                    tainted: false,
                    model: "test",
                },
            )
            .unwrap()
        };
        let a = block(&ids[0], &ids[1], "The fees block");
        let b = block(&ids[2], &ids[3], "The bus block");
        let fees = search_messages(&conn, "fees", &filters()).unwrap();
        assert!(fees.iter().all(|h| h.folded_into == Some(a.short_ref())));
        let bus = search_messages(&conn, "bus", &filters()).unwrap();
        assert!(bus.iter().all(|h| h.folded_into == Some(b.short_ref())));
        for hit in fees.iter().chain(bus.iter()) {
            let one = covering_fold(&conn, &hit.message)
                .unwrap()
                .map(|f| f.short_ref());
            assert_eq!(hit.folded_into, one);
        }
    }

    #[test]
    fn private_chats_are_searched_only_when_asked() {
        let (conn, t, _) = setup();
        let secret = create_thread(&conn, "Clinic", "user", "web")
            .unwrap()
            .thread_id;
        let a = add_message(&conn, &secret, "user", "The clinic bus leaves at nine")
            .unwrap()
            .message_id;
        let b = add_message(&conn, &secret, "assistant", "Noted")
            .unwrap()
            .message_id;
        crate::chat::set_thread_private(&conn, &secret, true).unwrap();
        insert(
            &conn,
            &NewFold {
                thread_id: &secret,
                tier: 1,
                first_msg_id: &a,
                last_msg_id: &b,
                message_count: 2,
                summary: "Clinic visit and the bus there",
                source_tokens: 40,
                summary_tokens: 12,
                tainted: false,
                model: "test",
            },
        )
        .unwrap();
        let hidden = search_messages(&conn, "bus", &filters()).unwrap();
        assert!(hidden.iter().all(|h| h.message.thread_id == t));
        assert!(
            search_folds(&conn, "clinic", &filters())
                .unwrap()
                .is_empty()
        );
        let open = Filters {
            include_private: true,
            ..filters()
        };
        let all = search_messages(&conn, "bus", &open).unwrap();
        assert!(all.iter().any(|h| h.message.thread_id == secret));
        assert_eq!(search_folds(&conn, "clinic", &open).unwrap().len(), 1);
    }

    #[test]
    fn search_can_keep_only_messages_with_files_or_links() {
        let (conn, t, _) = setup();
        add_message(
            &conn,
            &t,
            "user",
            "Receipt for the bus <hq-attachments>[{\"name\":\"r.pdf\"}]</hq-attachments>",
        )
        .unwrap();
        add_message(
            &conn,
            &t,
            "assistant",
            "The bus times are at https://example.com/buses",
        )
        .unwrap();
        let only = |has| Filters {
            has: Some(has),
            ..filters()
        };
        let files = search_messages(&conn, "bus", &only(Has::Files)).unwrap();
        assert_eq!(files.len(), 1);
        assert!(files[0].message.content.contains("Receipt"));
        let links = search_messages(&conn, "bus", &only(Has::Links)).unwrap();
        assert_eq!(links.len(), 1);
        assert!(links[0].message.content.contains("example.com"));
        assert_eq!(search_messages(&conn, "bus", &filters()).unwrap().len(), 4);
        assert_eq!(Has::parse("files"), Some(Has::Files));
        assert_eq!(Has::parse("photos"), None);
    }

    #[test]
    fn no_all_terms_match_falls_back_to_any() {
        let (conn, _, _) = setup();
        let hits = search_messages(&conn, "bus helicopter", &filters()).unwrap();
        assert_eq!(hits.len(), 2);
    }

    #[test]
    fn deleted_messages_leave_the_index() {
        let (conn, t, ids) = setup();
        delete_messages_from(&conn, &t, &ids[2]).unwrap();
        assert!(
            search_messages(&conn, "bus", &filters())
                .unwrap()
                .is_empty()
        );
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM chat_fts", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 2);
    }

    #[test]
    fn a_folded_message_names_its_block_and_folds_are_searchable() {
        let (conn, t, ids) = setup();
        let fold = insert(
            &conn,
            &NewFold {
                thread_id: &t,
                tier: 1,
                first_msg_id: &ids[0],
                last_msg_id: &ids[1],
                message_count: 2,
                summary: "Goal as of this block: term two school fees, UGX 1,350,000",
                source_tokens: 40,
                summary_tokens: 12,
                tainted: false,
                model: "test",
            },
        )
        .unwrap();
        let hits = search_messages(&conn, "fees", &filters()).unwrap();
        assert!(hits.iter().all(|h| h.folded_into == Some(fold.short_ref())));
        let bus = search_messages(&conn, "bus", &filters()).unwrap();
        assert!(bus.iter().all(|h| h.folded_into.is_none()));
        let folds = search_folds(&conn, "school", &filters()).unwrap();
        assert_eq!(folds[0].fold_ref, fold.short_ref());

        store_fold_embedding(&conn, &fold, "m", &[1.0, 0.0]).unwrap();
        let near = search_folds_by_meaning(&conn, &[0.9, 0.1], "m", &filters(), 0.5).unwrap();
        assert_eq!(near.len(), 1);
        assert!(
            search_folds_by_meaning(&conn, &[0.0, 1.0], "m", &filters(), 0.5)
                .unwrap()
                .is_empty()
        );
        assert!(
            search_folds_by_meaning(&conn, &[1.0, 0.0], "other", &filters(), 0.5)
                .unwrap()
                .is_empty()
        );

        // Deleting the folded messages takes the block, its index row and its vector with it.
        delete_messages_from(&conn, &t, &ids[0]).unwrap();
        assert!(
            search_folds(&conn, "school", &filters())
                .unwrap()
                .is_empty()
        );
        let vectors: i64 = conn
            .query_row("SELECT COUNT(*) FROM thread_fold_embeddings", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(vectors, 0);
    }
}
