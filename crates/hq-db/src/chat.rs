use anyhow::Result;
use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatThread {
    pub thread_id: String,
    pub title: String,
    pub thread_type: String,
    pub initiated_by: String,
    pub status: String,
    #[serde(serialize_with = "crate::wire_time::utc")]
    pub created_at: String,
    #[serde(serialize_with = "crate::wire_time::utc")]
    pub updated_at: String,
    pub last_message_preview: Option<String>,
    pub unread_count: i64,
    pub note_path: Option<String>,
    /// Origin platform: `web` (native Web UI chat), `telegram` or `discord`.
    #[serde(default = "default_platform")]
    pub platform: String,
    /// External chat/channel/contact identifier on the origin platform (e.g. a
    /// Telegram chat_id or a Discord channel_id). `None` for `web` threads.
    #[serde(default)]
    pub external_id: Option<String>,
    /// The owner marked this chat Private: no memory is brought up in it and none is learned
    /// from it.
    #[serde(default)]
    pub private: bool,
}

fn default_platform() -> String {
    "web".to_string()
}

/// The one thread per install that every surface appends to (`docs/plans/one-assistant.md`).
pub const MAIN_THREAD_TYPE: &str = "main";
/// A thread a machine opened, such as an MCP client's `hq_ask`: kept for the caller that owns it,
/// never listed as a chat and left out of default search.
pub const MACHINE_THREAD_TYPE: &str = "machine";
/// A topic's own chat (`topics::chat`): the owner's chat like the main one, beside it.
pub const TOPIC_THREAD_TYPE: &str = "topic";
/// The places a message can be recorded from. Display provenance only: it grants nothing.
pub const RECORDED_VIA: &[&str] = &["web", "android", "desktop", "telegram", "discord", "cli"];
/// The main thread's title until the owner renames it.
const MAIN_THREAD_TITLE: &str = "HQ";

/// The main thread, made on first use. Safe to race: the unique index on the `main` type keeps a
/// second insert out, and both callers then read the same row.
pub fn main_thread(conn: &Connection) -> Result<ChatThread> {
    if let Some(t) = find_main_thread(conn)? {
        return Ok(t);
    }
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "INSERT OR IGNORE INTO chat_threads
            (thread_id, title, thread_type, initiated_by, status, created_at, updated_at)
         VALUES (?1, ?2, ?3, 'user', 'active', ?4, ?4)",
        params![
            Uuid::new_v4().to_string(),
            MAIN_THREAD_TITLE,
            MAIN_THREAD_TYPE,
            now
        ],
    )?;
    find_main_thread(conn)?.ok_or_else(|| anyhow::anyhow!("main thread not found after create"))
}

/// Whether `thread_id` is the main thread.
pub fn is_main_thread(conn: &Connection, thread_id: &str) -> Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM chat_threads WHERE thread_id = ?1 AND thread_type = ?2",
            params![thread_id, MAIN_THREAD_TYPE],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// Whether `thread_id` is a topic's own chat.
pub fn is_topic_thread(conn: &Connection, thread_id: &str) -> Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM chat_threads WHERE thread_id = ?1 AND thread_type = ?2",
            params![thread_id, TOPIC_THREAD_TYPE],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// Whether `thread_id` is one of the owner's standing chats: the main thread or a topic's own.
/// Neither is ever Private, archived or named after its first message.
pub fn is_owner_thread(conn: &Connection, thread_id: &str) -> Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM chat_threads WHERE thread_id = ?1 AND thread_type IN (?2, ?3)",
            params![thread_id, MAIN_THREAD_TYPE, TOPIC_THREAD_TYPE],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// The ids of the owner's standing chats, the main thread first.
pub fn owner_thread_ids(conn: &Connection) -> Result<Vec<String>> {
    Ok(conn
        .prepare(
            "SELECT thread_id FROM chat_threads WHERE thread_type IN (?1, ?2)
              ORDER BY thread_type <> ?1, created_at, rowid",
        )?
        .query_map(params![MAIN_THREAD_TYPE, TOPIC_THREAD_TYPE], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

/// The prefix of a web chat's approval scope (`web:<thread>`).
const WEB_SCOPE_PREFIX: &str = "web:";

/// The scope the owner's allows are kept under. A topic chat shares the main chat's, so an allow
/// given in one is not asked again in the other. Every other scope is its own, and so is one that
/// cannot be read: a failure only ever means being asked again.
pub fn allow_scope(conn: &Connection, scope: &str) -> String {
    let shared = scope
        .strip_prefix(WEB_SCOPE_PREFIX)
        .filter(|t| is_topic_thread(conn, t).unwrap_or(false))
        .and_then(|_| find_main_thread(conn).ok().flatten())
        .map(|main| format!("{WEB_SCOPE_PREFIX}{}", main.thread_id));
    shared.unwrap_or_else(|| scope.to_string())
}

/// The main thread if it exists yet, without making it.
pub fn find_main_thread(conn: &Connection) -> Result<Option<ChatThread>> {
    let id = conn
        .query_row(
            "SELECT thread_id FROM chat_threads WHERE thread_type = ?1",
            [MAIN_THREAD_TYPE],
            |row| row.get::<_, String>(0),
        )
        .optional()?;
    match id {
        Some(id) => get_thread(conn, &id),
        None => Ok(None),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub message_id: String,
    pub thread_id: String,
    pub role: String,
    pub content: String,
    #[serde(serialize_with = "crate::wire_time::utc")]
    pub created_at: String,
}

pub fn create_thread(
    conn: &Connection,
    title: &str,
    initiated_by: &str,
    thread_type: &str,
) -> Result<ChatThread> {
    let thread_id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "INSERT INTO chat_threads
            (thread_id, title, thread_type, initiated_by, status, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, 'active', ?5, ?6)",
        params![thread_id, title, thread_type, initiated_by, now, now],
    )?;
    get_thread(conn, &thread_id)?.ok_or_else(|| anyhow::anyhow!("thread not found after create"))
}

pub fn get_thread(conn: &Connection, thread_id: &str) -> Result<Option<ChatThread>> {
    let result = conn
        .query_row(
            "SELECT thread_id, title, thread_type, initiated_by, status,
                    created_at, updated_at, last_message_preview, unread_count, note_path,
                    platform, external_id, private
               FROM chat_threads WHERE thread_id = ?1",
            params![thread_id],
            |row| {
                Ok(ChatThread {
                    thread_id: row.get(0)?,
                    title: row.get(1)?,
                    thread_type: row.get(2)?,
                    initiated_by: row.get(3)?,
                    status: row.get(4)?,
                    created_at: row.get(5)?,
                    updated_at: row.get(6)?,
                    last_message_preview: row.get(7)?,
                    unread_count: row.get(8)?,
                    note_path: row.get(9)?,
                    platform: row.get(10)?,
                    external_id: row.get(11)?,
                    private: row.get::<_, i64>(12)? != 0,
                })
            },
        )
        .optional()?;
    Ok(result)
}

/// The thread a chat platform conversation is mirrored into, if it has one.
pub fn find_platform_thread(
    conn: &Connection,
    platform: &str,
    external_id: &str,
) -> Result<Option<String>> {
    conn.query_row(
        "SELECT thread_id FROM chat_threads WHERE platform = ?1 AND external_id = ?2",
        params![platform, external_id],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .map_err(Into::into)
}

/// Find the thread bound to a given platform + external chat/channel/contact id, or
/// create one if none exists yet. Idempotent: repeated calls for the same
/// `(platform, external_id)` always return the same thread.
pub fn find_or_create_platform_thread(
    conn: &Connection,
    platform: &str,
    external_id: &str,
    title: &str,
) -> Result<ChatThread> {
    let existing = conn
        .query_row(
            "SELECT thread_id FROM chat_threads WHERE platform = ?1 AND external_id = ?2",
            params![platform, external_id],
            |row| row.get::<_, String>(0),
        )
        .optional()?;

    if let Some(thread_id) = existing {
        return get_thread(conn, &thread_id)?
            .ok_or_else(|| anyhow::anyhow!("thread not found after lookup"));
    }

    let thread_id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "INSERT INTO chat_threads
            (thread_id, title, thread_type, initiated_by, status, created_at, updated_at,
             platform, external_id)
         VALUES (?1, ?2, 'relay', ?3, 'active', ?4, ?5, ?6, ?7)",
        params![thread_id, title, platform, now, now, platform, external_id],
    )?;
    get_thread(conn, &thread_id)?.ok_or_else(|| anyhow::anyhow!("thread not found after create"))
}

pub fn set_thread_title(conn: &Connection, thread_id: &str, title: &str) -> Result<()> {
    conn.execute(
        "UPDATE chat_threads SET title = ?1 WHERE thread_id = ?2",
        params![title, thread_id],
    )?;
    Ok(())
}

/// Marks a chat Private, or lets HQ remember in it again. False when there is no such chat.
/// The main thread can never be Private: it is the one every surface writes to, so closing it would
/// hide the owner's own chat behind the lock. Private chats stay separate threads.
pub fn set_thread_private(conn: &Connection, thread_id: &str, private: bool) -> Result<bool> {
    if private {
        let kind: Option<String> = conn
            .query_row(
                "SELECT thread_type FROM chat_threads WHERE thread_id = ?1",
                [thread_id],
                |row| row.get(0),
            )
            .optional()?;
        if matches!(kind.as_deref(), Some(MAIN_THREAD_TYPE | TOPIC_THREAD_TYPE)) {
            anyhow::bail!(
                "the main chat cannot be made Private; start a Private chat for this instead"
            );
        }
    }
    Ok(conn.execute(
        "UPDATE chat_threads SET private = ?2 WHERE thread_id = ?1",
        params![thread_id, private],
    )? > 0)
}

/// Whether this chat is Private. Anything that cannot be read counts as Private: a chat the
/// owner may have closed off must never leak or be learned from because the lookup failed.
pub fn thread_is_private(conn: &Connection, thread_id: &str) -> bool {
    conn.query_row(
        "SELECT private FROM chat_threads WHERE thread_id = ?1",
        [thread_id],
        |row| row.get::<_, i64>(0),
    )
    .optional()
    .map_or(true, |v| v.unwrap_or(0) != 0)
}

pub fn list_threads(
    conn: &Connection,
    limit: i64,
    offset: i64,
    platform: Option<&str>,
) -> Result<Vec<ChatThread>> {
    let base = "SELECT thread_id, title, thread_type, initiated_by, status,
                created_at, updated_at, last_message_preview, unread_count, note_path,
                platform, external_id, private
           FROM chat_threads
          WHERE status = 'active' AND thread_type NOT IN ('machine', 'topic')";

    let map_row = |row: &rusqlite::Row| -> rusqlite::Result<ChatThread> {
        Ok(ChatThread {
            thread_id: row.get(0)?,
            title: row.get(1)?,
            thread_type: row.get(2)?,
            initiated_by: row.get(3)?,
            status: row.get(4)?,
            created_at: row.get(5)?,
            updated_at: row.get(6)?,
            last_message_preview: row.get(7)?,
            unread_count: row.get(8)?,
            note_path: row.get(9)?,
            platform: row.get(10)?,
            external_id: row.get(11)?,
            private: row.get::<_, i64>(12)? != 0,
        })
    };

    let mut out = Vec::new();
    if let Some(platform) = platform {
        let sql = format!(
            "{base} AND platform = ?1 ORDER BY updated_at DESC, created_at DESC, thread_id DESC LIMIT ?2 OFFSET ?3"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![platform, limit, offset], map_row)?;
        for row in rows {
            out.push(row?);
        }
    } else {
        let sql = format!(
            "{base} ORDER BY updated_at DESC, created_at DESC, thread_id DESC LIMIT ?1 OFFSET ?2"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![limit, offset], map_row)?;
        for row in rows {
            out.push(row?);
        }
    }
    Ok(out)
}

/// The `meta` key of a line HQ posts into a chat for the owner to read (a task finished). Such a
/// line is data about the work, not something HQ said in a turn: it is shown to the owner and kept
/// out of what a model is given as the chat's history, summaries included.
pub const NOTICE_KEY: &str = "notice";

/// The `meta` key of a reply the owner marked "I checked this, it is safe". Written only by
/// [`mark_reviewed`], which only the owner's route calls; the original `taint` stamp stays.
pub const REPLY_REVIEWED_KEY: &str = "taint_reviewed";

/// Marks assistant replies of a thread reviewed by the owner, at `at` (RFC 3339). Returns how many
/// were marked. Only a reply whose meta is valid JSON can carry the marker, so one that cannot be
/// read stays as tainted as it was. Never called by a tool, the MCP gateway or agent code
/// (`crates/hq-web/tests/reviewed_stays_with_the_owner.rs`).
pub fn mark_reviewed(
    conn: &Connection,
    thread_id: &str,
    message_ids: &[String],
    at: &str,
) -> Result<usize> {
    let mut marked = 0;
    for id in message_ids {
        marked += conn.execute(
            "UPDATE chat_messages
                SET meta = json_set(COALESCE(meta, '{}'), '$.taint_reviewed', ?3)
              WHERE thread_id = ?1 AND message_id = ?2 AND role = 'assistant'
                AND json_valid(COALESCE(meta, '{}'))",
            params![thread_id, id, at],
        )?;
    }
    Ok(marked)
}

/// A message with its web-chat metadata (tool calls, reasoning), parsed from the `meta` column.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredMessage {
    #[serde(flatten)]
    pub message: ChatMessage,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "with_step_words"
    )]
    pub meta: Option<serde_json::Value>,
    /// Where the message was written or delivered (`web`, `android`, `desktop`, `telegram`,
    /// `discord`, `cli`). `None` for messages from before migration 167: read those as their
    /// thread's platform.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recorded_via: Option<String>,
    /// Reply-to, star and off the record (migration 168).
    #[serde(flatten)]
    pub marks: Marks,
}

/// Replies saved before HQ sent the plain line for each step get it as they are served.
fn with_step_words<S: serde::Serializer>(
    meta: &Option<serde_json::Value>,
    out: S,
) -> std::result::Result<S::Ok, S::Error> {
    let mut meta = meta.clone();
    if let Some(meta) = &mut meta {
        hq_core::step_words::fill_steps(meta);
    }
    meta.serialize(out)
}

/// What the owner's app marked a message with. Set by the server from the owner's send or tap,
/// never by the model.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marks {
    /// The message this one answers, in the same thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<String>,
    /// When the owner starred it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starred_at: Option<String>,
    /// Sent off the record, or written in reply to such a message.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub off_record: bool,
}

impl StoredMessage {
    /// Whether this is an owner-facing notice ([`NOTICE_KEY`]) and so not part of the model's history.
    pub fn is_notice(&self) -> bool {
        self.meta
            .as_ref()
            .is_some_and(|m| m.get(NOTICE_KEY).is_some())
    }
}

/// Posts a notice into a thread: an assistant-looking line the owner reads, marked so no model is
/// shown it as history. `notice` is a small JSON object (`kind` and ids), never free text.
pub fn add_notice(
    conn: &Connection,
    thread_id: &str,
    content: &str,
    notice: &serde_json::Value,
) -> Result<ChatMessage> {
    let meta = serde_json::json!({ NOTICE_KEY: notice });
    add_message_with_meta(conn, thread_id, "assistant", content, Some(&meta))
}

/// Whether a notice of `kind` about `subject` is already in the thread, so a repeat is not posted.
pub fn notice_exists(
    conn: &Connection,
    thread_id: &str,
    kind: &str,
    subject: &str,
) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM chat_messages WHERE thread_id = ?1 \
           AND json_extract(meta, '$.notice.kind') = ?2 AND json_extract(meta, '$.notice.subject') = ?3)",
        params![thread_id, kind, subject],
        |r| r.get(0),
    )?)
}

/// The columns [`stored_row`] reads, in order, for a `chat_messages` row aliased or not.
pub(crate) const STORED_COLUMNS: &str = "message_id, thread_id, role, content, created_at, meta, recorded_via, reply_to, starred_at, off_record";

const PREVIEW_CHARS: usize = 120;

pub fn add_message(
    conn: &Connection,
    thread_id: &str,
    role: &str,
    content: &str,
) -> Result<ChatMessage> {
    add_message_with_meta(conn, thread_id, role, content, None)
}

/// `add_message` plus a JSON `meta` blob stored beside it.
pub fn add_message_with_meta(
    conn: &Connection,
    thread_id: &str,
    role: &str,
    content: &str,
    meta: Option<&serde_json::Value>,
) -> Result<ChatMessage> {
    add_message_via(conn, thread_id, role, content, meta, None)
}

/// `add_message_via` without marks.
pub fn add_message_via(
    conn: &Connection,
    thread_id: &str,
    role: &str,
    content: &str,
    meta: Option<&serde_json::Value>,
    via: Option<&str>,
) -> Result<ChatMessage> {
    add_message_marked(conn, thread_id, role, content, meta, via, &Marks::default())
}

/// `add_message_with_meta` that also records where the message came from and how the owner's app
/// marked it. `via` and `marks` are set by the server from the connection or relay, never by the
/// model; a `via` outside [`RECORDED_VIA`] is stored as `None`, a `reply_to` that is not in this
/// thread is dropped, and `starred_at` is ignored (a message is starred after it exists).
pub fn add_message_marked(
    conn: &Connection,
    thread_id: &str,
    role: &str,
    content: &str,
    meta: Option<&serde_json::Value>,
    via: Option<&str>,
    marks: &Marks,
) -> Result<ChatMessage> {
    let via = via.filter(|v| RECORDED_VIA.contains(v));
    let reply_to = match marks.reply_to.as_deref() {
        Some(id) => message_position(conn, thread_id, id)?.map(|_| id.to_string()),
        None => None,
    };
    let message_id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    let preview: String = content.chars().take(PREVIEW_CHARS).collect();
    // The one write-time seam for `meta.work` (`work_stamp`): every message passes through here.
    let stamped = crate::work_stamp::stamp_meta(conn, meta);
    let meta_text = stamped.as_ref().or(meta).map(serde_json::Value::to_string);

    // One unit: the message, its chat's place in the list and its topic.
    crate::write_tx::atomically(conn, "add_message", || -> Result<()> {
        conn.execute(
        "INSERT INTO chat_messages
            (message_id, thread_id, role, content, created_at, meta, recorded_via, reply_to, off_record)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            message_id,
            thread_id,
            role,
            content,
            now,
            meta_text,
            via,
            reply_to,
            marks.off_record
        ],
    )?;

        conn.execute(
            "UPDATE chat_threads SET updated_at = ?1, last_message_preview = ?2
          WHERE thread_id = ?3",
            params![now, preview, thread_id],
        )?;

        // What is written in a topic's chat belongs to the topic (`topics::chat`). Best effort, as below.
        if let Err(e) = crate::topics::chat::file_message(conn, thread_id, &message_id, role, &now)
        {
            tracing::warn!(thread_id, "a topic chat message was not filed: {e:#}");
        }

        // Work on an initiative opens its topic (`topics::initiative`). Best effort: a message is never
        // refused for want of a topic.
        if let Some(work) = stamped
            .as_ref()
            .or(meta)
            .and_then(|m| m.get(crate::topics::wire::WORK_META_KEY))
            .and_then(|w| serde_json::from_value::<crate::topics::wire::WorkStamp>(w.clone()).ok())
            && let Err(e) = crate::topics::initiative::assign_on_write(
                conn,
                thread_id,
                &message_id,
                &now,
                &work,
            )
        {
            tracing::warn!(thread_id, "topic for a work message was not set: {e:#}");
        }
        Ok(())
    })?;

    Ok(ChatMessage {
        message_id,
        thread_id: thread_id.to_string(),
        role: role.to_string(),
        content: content.to_string(),
        created_at: now,
    })
}

/// The most recent `limit` messages of a thread, oldest first.
pub fn get_messages(conn: &Connection, thread_id: &str, limit: i64) -> Result<Vec<ChatMessage>> {
    let mut stmt = conn.prepare(
        "SELECT message_id, thread_id, role, content, created_at FROM (
            SELECT rowid AS rid, message_id, thread_id, role, content, created_at
              FROM chat_messages
             WHERE thread_id = ?1
             ORDER BY created_at DESC, rowid DESC
             LIMIT ?2
         ) ORDER BY created_at ASC, rid ASC",
    )?;
    let rows = stmt.query_map(params![thread_id, limit], |row| {
        Ok(ChatMessage {
            message_id: row.get(0)?,
            thread_id: row.get(1)?,
            role: row.get(2)?,
            content: row.get(3)?,
            created_at: row.get(4)?,
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

/// Up to `limit` messages with their meta, oldest first: the newest ones, or
/// with `before` the ones just older than that message. An unknown `before`
/// returns nothing rather than the newest page.
pub fn get_messages_page(
    conn: &Connection,
    thread_id: &str,
    limit: i64,
    before: Option<&str>,
) -> Result<Vec<StoredMessage>> {
    let cursor = match before {
        Some(id) => match message_position(conn, thread_id, id)? {
            Some(pos) => Some(pos),
            None => return Ok(Vec::new()),
        },
        None => None,
    };
    let (created, rowid) = cursor.unzip();
    let mut stmt = conn.prepare(&format!(
        "SELECT {STORED_COLUMNS} FROM (
            SELECT rowid AS rid, {STORED_COLUMNS}
              FROM chat_messages
             WHERE thread_id = ?1 AND (?2 IS NULL OR (created_at, rowid) < (?2, ?3))
             ORDER BY created_at DESC, rowid DESC
             LIMIT ?4
         ) ORDER BY created_at ASC, rid ASC"
    ))?;
    let rows = stmt.query_map(params![thread_id, created, rowid, limit], stored_row)?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(Into::into)
}

/// Up to `limit` messages just newer than `after`, oldest first. The forward twin of
/// `get_messages_page`'s `before`: a client that jumped into the middle of a chat pages down with
/// it. An unknown `after` returns nothing.
pub fn get_messages_after(
    conn: &Connection,
    thread_id: &str,
    after: &str,
    limit: i64,
) -> Result<Vec<StoredMessage>> {
    let Some((created, rowid)) = message_position(conn, thread_id, after)? else {
        return Ok(Vec::new());
    };
    let mut stmt = conn.prepare(&format!(
        "SELECT {STORED_COLUMNS}
           FROM chat_messages
          WHERE thread_id = ?1 AND (created_at, rowid) > (?2, ?3)
          ORDER BY created_at ASC, rowid ASC
          LIMIT ?4"
    ))?;
    let rows = stmt.query_map(params![thread_id, created, rowid, limit], stored_row)?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(Into::into)
}

/// A window of a chat around one message, for a search result that jumps to its place.
#[derive(Debug, Clone, Serialize)]
pub struct MessageWindow {
    /// Oldest first; the target message is in it.
    pub messages: Vec<StoredMessage>,
    /// Older messages exist before the first one returned.
    pub has_older: bool,
    /// Newer messages exist after the last one returned.
    pub has_newer: bool,
}

/// The message `message_id` with up to `before` older and `after` newer neighbours in its thread.
/// `None` when the message is not in that thread, so a stale search result fails cleanly.
pub fn messages_around(
    conn: &Connection,
    thread_id: &str,
    message_id: &str,
    before: i64,
    after: i64,
) -> Result<Option<MessageWindow>> {
    let Some((created, rowid)) = message_position(conn, thread_id, message_id)? else {
        return Ok(None);
    };
    let (before, after) = (before.max(0), after.max(0));
    let mut stmt = conn.prepare(&format!(
        "SELECT {STORED_COLUMNS}
           FROM chat_messages
          WHERE thread_id = ?1 AND (created_at, rowid) < (?2, ?3)
          ORDER BY created_at DESC, rowid DESC
          LIMIT ?4"
    ))?;
    // One extra row each way tells whether more exists without a second count query.
    let mut older = stmt
        .query_map(params![thread_id, created, rowid, before + 1], stored_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let has_older = older.len() as i64 > before;
    older.truncate(before as usize);
    older.reverse();

    let target = conn.query_row(
        &format!(
            "SELECT {STORED_COLUMNS} FROM chat_messages WHERE thread_id = ?1 AND message_id = ?2"
        ),
        params![thread_id, message_id],
        stored_row,
    )?;
    let mut newer = get_messages_after(conn, thread_id, message_id, after + 1)?;
    let has_newer = newer.len() as i64 > after;
    newer.truncate(after as usize);

    let mut messages = older;
    messages.push(target);
    messages.append(&mut newer);
    Ok(Some(MessageWindow {
        messages,
        has_older,
        has_newer,
    }))
}

/// A [`STORED_COLUMNS`] row.
pub(crate) fn stored_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredMessage> {
    let meta: Option<String> = row.get(5)?;
    Ok(StoredMessage {
        message: ChatMessage {
            message_id: row.get(0)?,
            thread_id: row.get(1)?,
            role: row.get(2)?,
            content: row.get(3)?,
            created_at: row.get(4)?,
        },
        meta: meta.and_then(|m| serde_json::from_str(&m).ok()),
        recorded_via: row.get(6)?,
        marks: Marks {
            reply_to: row.get(7)?,
            starred_at: row.get(8)?,
            off_record: row.get(9)?,
        },
    })
}

/// Stars or unstars a message. Returns false when it is not in that thread.
pub fn set_starred(
    conn: &Connection,
    thread_id: &str,
    message_id: &str,
    starred: bool,
) -> Result<bool> {
    let at = starred.then(|| Utc::now().to_rfc3339());
    let n = conn.execute(
        "UPDATE chat_messages SET starred_at = CASE WHEN ?3 IS NULL THEN NULL ELSE COALESCE(starred_at, ?3) END
          WHERE thread_id = ?1 AND message_id = ?2",
        params![thread_id, message_id, at],
    )?;
    Ok(n > 0)
}

/// One message of a thread with its meta and marks, or `None` when it is not in that thread.
pub fn get_stored(
    conn: &Connection,
    thread_id: &str,
    message_id: &str,
) -> Result<Option<StoredMessage>> {
    conn.query_row(
        &format!(
            "SELECT {STORED_COLUMNS} FROM chat_messages WHERE thread_id = ?1 AND message_id = ?2"
        ),
        params![thread_id, message_id],
        stored_row,
    )
    .optional()
    .map_err(Into::into)
}

/// Whether the owner's latest message in a thread went off the record. Memory reads this at the
/// start and end of a turn: an off-the-record turn looks nothing up and teaches HQ nothing. When
/// it cannot be read the answer is yes, so a failure never leaks.
pub fn latest_user_off_record(conn: &Connection, thread_id: &str) -> bool {
    conn.query_row(
        "SELECT off_record FROM chat_messages WHERE thread_id = ?1 AND role = 'user'
          ORDER BY created_at DESC, rowid DESC LIMIT 1",
        params![thread_id],
        |row| row.get::<_, bool>(0),
    )
    .optional()
    .map(|v| v.unwrap_or(false))
    .unwrap_or(true)
}

/// The owner's message a turn answered: the newest user message in `thread_id` with exactly this
/// text, else the newest user message of the thread. A thread runs one turn at a time, so the
/// newest is the one answered unless the owner has already sent the next, in which case the
/// exact-text match is the safe one. None when the thread has no user message.
pub fn message_answered(conn: &Connection, thread_id: &str, text: &str) -> Option<String> {
    let exact = |sql: &str, p: &[&dyn rusqlite::ToSql]| {
        conn.query_row(sql, p, |row| row.get::<_, String>(0))
            .optional()
            .ok()
            .flatten()
    };
    exact(
        "SELECT message_id FROM chat_messages WHERE thread_id = ?1 AND role = 'user' AND content = ?2
          ORDER BY created_at DESC, rowid DESC LIMIT 1",
        &[&thread_id, &text],
    )
    .or_else(|| {
        exact(
            "SELECT message_id FROM chat_messages WHERE thread_id = ?1 AND role = 'user'
              ORDER BY created_at DESC, rowid DESC LIMIT 1",
            &[&thread_id],
        )
    })
}

/// Where a message sits in its thread's order, or None when it is not in that thread.
pub(crate) fn message_position(
    conn: &Connection,
    thread_id: &str,
    message_id: &str,
) -> Result<Option<(String, i64)>> {
    conn.query_row(
        "SELECT created_at, rowid FROM chat_messages WHERE thread_id = ?1 AND message_id = ?2",
        params![thread_id, message_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .optional()
    .map_err(Into::into)
}

/// Deletes a message and every later one in its thread (an edit or a
/// regenerate replaces them). Returns how many went; 0 when the message is
/// not in that thread. The thread's preview falls back to its new last message.
pub fn delete_messages_from(conn: &Connection, thread_id: &str, message_id: &str) -> Result<usize> {
    crate::write_tx::atomically(conn, "delete_messages", || {
        let Some((created, rowid)) = message_position(conn, thread_id, message_id)? else {
            return Ok(0);
        };
        // Fold blocks that summarize a deleted message would put it back in the model's view.
        crate::thread_folds::drop_reaching(conn, thread_id, message_id)?;
        let doomed = crate::topics::cascade::before_delete(conn, thread_id, &created, rowid)?;
        let deleted = conn.execute(
            "DELETE FROM chat_messages WHERE thread_id = ?1 AND (created_at, rowid) >= (?2, ?3)",
            params![thread_id, created, rowid],
        )?;
        // Topic rows of the deleted messages went with them; drop the folds and topics left empty.
        crate::topics::cascade::after_delete(conn, &doomed)?;
        let last: Option<String> = conn
        .query_row(
            "SELECT content FROM chat_messages WHERE thread_id = ?1 ORDER BY created_at DESC, rowid DESC LIMIT 1",
            params![thread_id],
            |row| row.get(0),
        )
        .optional()?;
        let preview = last.map(|c| c.chars().take(PREVIEW_CHARS).collect::<String>());
        conn.execute(
            "UPDATE chat_threads SET last_message_preview = ?1 WHERE thread_id = ?2",
            params![preview, thread_id],
        )?;
        Ok(deleted)
    })
}

/// The evidence form a graph relation uses to point at one chat message:
/// `chat:<thread_id>/<message_id>`.
pub fn evidence_ref(thread_id: &str, message_id: &str) -> String {
    format!("chat:{thread_id}/{message_id}")
}

/// Whether `evidence` has the `chat:<thread_id>/<message_id>` shape (ids of hex and dashes).
pub fn is_evidence_ref(evidence: &str) -> bool {
    parse_evidence_ref(evidence).is_some()
}

/// The thread a `chat:` evidence ref points into, for scoping a read to the threads a caller may see.
pub fn evidence_thread(evidence: &str) -> Option<&str> {
    parse_evidence_ref(evidence).map(|(thread, _)| thread)
}

fn parse_evidence_ref(evidence: &str) -> Option<(&str, &str)> {
    let (thread, message) = evidence.trim().strip_prefix("chat:")?.split_once('/')?;
    let ok = |s: &str| s.len() >= 8 && s.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
    (ok(thread) && ok(message)).then_some((thread, message))
}

/// The chat message a `chat:` evidence ref points at, if it still exists.
pub fn read_evidence(conn: &Connection, evidence: &str) -> Result<Option<ChatMessage>> {
    let Some((thread, message)) = parse_evidence_ref(evidence) else {
        return Ok(None);
    };
    conn.query_row(
        "SELECT message_id, thread_id, role, content, created_at FROM chat_messages
          WHERE thread_id = ?1 AND message_id = ?2",
        params![thread, message],
        |row| {
            Ok(ChatMessage {
                message_id: row.get(0)?,
                thread_id: row.get(1)?,
                role: row.get(2)?,
                content: row.get(3)?,
                created_at: row.get(4)?,
            })
        },
    )
    .optional()
    .map_err(Into::into)
}

/// Whether any chat message, in any thread (archived ones too), contains `needle`.
pub fn any_message_mentions(conn: &Connection, needle: &str) -> Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM chat_messages WHERE instr(content, ?1) > 0)",
        params![needle],
        |row| row.get(0),
    )
    .map_err(Into::into)
}

/// Undo an archive: back to active while the archive is at most `window_secs` old and nothing
/// changed the chat since (resolutions.md A6). Returns false otherwise.
pub fn unarchive_thread(conn: &Connection, thread_id: &str, window_secs: i64) -> Result<bool> {
    let n = conn.execute(
        "UPDATE chat_threads SET status = 'active', updated_at = ?3
          WHERE thread_id = ?1 AND status = 'archived'
            AND julianday(updated_at) >= julianday('now', ?2)",
        params![
            thread_id,
            format!("-{window_secs} seconds"),
            Utc::now().to_rfc3339()
        ],
    )?;
    Ok(n > 0)
}

/// Archives a chat. The main thread is never archived: every surface writes to it. Nor is a
/// topic's chat: it is part of the topic.
pub fn archive_thread(conn: &Connection, thread_id: &str) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "UPDATE chat_threads SET status = 'archived', updated_at = ?1
          WHERE thread_id = ?2 AND thread_type NOT IN ('main', 'topic')",
        params![now, thread_id],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mutation: the message is saved on its own. A failure in the next step then leaves a message
    /// in a chat whose place in the list never moved, and the sender told it was not saved.
    #[test]
    fn a_message_is_saved_with_its_chat_or_not_at_all() {
        let conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&conn).unwrap();
        let t = create_thread(&conn, "t", "user", "user").unwrap().thread_id;
        conn.execute_batch(
            "CREATE TEMP TRIGGER no_update BEFORE UPDATE ON main.chat_threads
             BEGIN SELECT RAISE(ABORT, 'disk full'); END",
        )
        .unwrap();
        assert!(add_message(&conn, &t, "user", "hello").is_err());
        conn.execute_batch("DROP TRIGGER no_update").unwrap();
        assert!(get_messages(&conn, &t, 10).unwrap().is_empty());

        let first = add_message(&conn, &t, "user", "hello").unwrap();
        conn.execute_batch(
            "CREATE TEMP TRIGGER no_update BEFORE UPDATE ON main.chat_threads
             BEGIN SELECT RAISE(ABORT, 'disk full'); END",
        )
        .unwrap();
        assert!(delete_messages_from(&conn, &t, &first.message_id).is_err());
        assert_eq!(get_messages(&conn, &t, 10).unwrap().len(), 1);
    }

    #[test]
    fn the_message_a_turn_answered_is_the_exact_text_else_the_newest_of_the_owner() {
        let conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&conn).unwrap();
        let t = create_thread(&conn, "t", "user", "user").unwrap().thread_id;
        assert_eq!(message_answered(&conn, &t, "hello"), None);
        let first = add_message(&conn, &t, "user", "remember that rent is due").unwrap();
        add_message(&conn, &t, "assistant", "Noted.").unwrap();
        let second = add_message(&conn, &t, "user", "and what about Friday").unwrap();
        // The owner already sent the next message: the exact text still finds its own.
        assert_eq!(
            message_answered(&conn, &t, "remember that rent is due").as_deref(),
            Some(first.message_id.as_str())
        );
        // Text that was changed on the way (context added) falls back to the newest of theirs.
        assert_eq!(
            message_answered(&conn, &t, "context + something else").as_deref(),
            Some(second.message_id.as_str())
        );
    }

    #[test]
    fn an_archive_is_undone_within_the_window_and_not_after() {
        let conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&conn).unwrap();
        let t = create_thread(&conn, "t", "user", "user").unwrap().thread_id;
        archive_thread(&conn, &t).unwrap();
        assert!(unarchive_thread(&conn, &t, 600).unwrap());
        assert!(
            !unarchive_thread(&conn, &t, 600).unwrap(),
            "only an archived chat"
        );
        archive_thread(&conn, &t).unwrap();
        conn.execute(
            "UPDATE chat_threads SET updated_at = datetime('now', '-11 minutes') WHERE thread_id = ?1",
            params![t],
        )
        .unwrap();
        assert!(!unarchive_thread(&conn, &t, 600).unwrap(), "too late");
    }
    use crate::Database;

    #[test]
    fn a_chat_is_private_only_when_the_owner_says_so_and_a_failed_read_counts_as_private() {
        let conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&conn).unwrap();
        let t = create_thread(&conn, "t", "user", "user").unwrap().thread_id;
        assert!(
            !thread_is_private(&conn, &t),
            "off until the owner turns it on"
        );
        assert!(!get_thread(&conn, &t).unwrap().unwrap().private);

        assert!(set_thread_private(&conn, &t, true).unwrap());
        assert!(thread_is_private(&conn, &t));
        assert!(get_thread(&conn, &t).unwrap().unwrap().private);
        assert!(list_threads(&conn, 10, 0, None).unwrap()[0].private);

        assert!(set_thread_private(&conn, &t, false).unwrap());
        assert!(!thread_is_private(&conn, &t));
        assert!(!set_thread_private(&conn, "nope", true).unwrap());

        // A broken read must close the chat off, not open it.
        conn.execute_batch("DROP TABLE chat_threads").unwrap();
        assert!(thread_is_private(&conn, &t));
    }

    #[test]
    fn create_and_get_thread() -> Result<()> {
        let db = Database::open_memory()?;
        db.with_conn(|conn| {
            let t = create_thread(conn, "Test Thread", "user", "user")?;
            assert_eq!(t.title, "Test Thread");
            assert_eq!(t.status, "active");
            assert_eq!(t.thread_type, "user");

            let got = get_thread(conn, &t.thread_id)?.unwrap();
            assert_eq!(got.thread_id, t.thread_id);
            assert_eq!(got.unread_count, 0);
            Ok(())
        })
    }

    #[test]
    fn get_thread_missing_returns_none() -> Result<()> {
        let db = Database::open_memory()?;
        db.with_conn(|conn| {
            let result = get_thread(conn, "nonexistent-id")?;
            assert!(result.is_none());
            Ok(())
        })
    }

    #[test]
    fn list_threads_returns_active_only() -> Result<()> {
        let db = Database::open_memory()?;
        db.with_conn(|conn| {
            let t1 = create_thread(conn, "Thread 1", "user", "user")?;
            let t2 = create_thread(conn, "Thread 2", "user", "user")?;
            archive_thread(conn, &t1.thread_id)?;

            let active = list_threads(conn, 10, 0, None)?;
            assert_eq!(active.len(), 1);
            assert_eq!(active[0].thread_id, t2.thread_id);
            Ok(())
        })
    }

    #[test]
    fn add_and_get_messages_ordered() -> Result<()> {
        let db = Database::open_memory()?;
        db.with_conn(|conn| {
            let t = create_thread(conn, "Chat", "user", "user")?;
            add_message(conn, &t.thread_id, "user", "Hello")?;
            add_message(conn, &t.thread_id, "assistant", "Hi there")?;

            let msgs = get_messages(conn, &t.thread_id, 10)?;
            assert_eq!(msgs.len(), 2);
            assert_eq!(msgs[0].role, "user");
            assert_eq!(msgs[0].content, "Hello");
            assert_eq!(msgs[1].role, "assistant");

            let thread = get_thread(conn, &t.thread_id)?.unwrap();
            assert_eq!(thread.last_message_preview.as_deref(), Some("Hi there"));
            Ok(())
        })
    }

    #[test]
    fn get_messages_returns_newest_when_limited() -> Result<()> {
        let db = Database::open_memory()?;
        db.with_conn(|conn| {
            let t = create_thread(conn, "Long", "user", "user")?;
            for i in 0..5 {
                add_message(conn, &t.thread_id, "user", &format!("m{i}"))?;
            }
            let msgs = get_messages(conn, &t.thread_id, 2)?;
            let contents: Vec<_> = msgs.iter().map(|m| m.content.as_str()).collect();
            assert_eq!(contents, vec!["m3", "m4"]);
            Ok(())
        })
    }

    #[test]
    fn pages_walk_back_through_history_with_meta() -> Result<()> {
        let db = Database::open_memory()?;
        db.with_conn(|conn| {
            let t = create_thread(conn, "Paged", "user", "user")?;
            let mut ids = Vec::new();
            for i in 0..5 {
                ids.push(add_message(conn, &t.thread_id, "user", &format!("m{i}"))?.message_id);
            }
            let meta = serde_json::json!({"tool_steps": [{"id": "c1", "name": "bash"}]});
            add_message_with_meta(conn, &t.thread_id, "assistant", "done", Some(&meta))?;

            let newest = get_messages_page(conn, &t.thread_id, 2, None)?;
            let contents: Vec<_> = newest.iter().map(|m| m.message.content.as_str()).collect();
            assert_eq!(contents, vec!["m4", "done"]);
            assert_eq!(newest[1].meta.as_ref(), Some(&meta));
            assert!(newest[0].meta.is_none());

            let older = get_messages_page(conn, &t.thread_id, 3, Some(&ids[4]))?;
            let contents: Vec<_> = older.iter().map(|m| m.message.content.as_str()).collect();
            assert_eq!(contents, vec!["m1", "m2", "m3"]);
            assert!(get_messages_page(conn, &t.thread_id, 3, Some("missing"))?.is_empty());
            Ok(())
        })
    }

    #[test]
    fn deleting_from_a_message_drops_it_and_everything_after() -> Result<()> {
        let db = Database::open_memory()?;
        db.with_conn(|conn| {
            let t = create_thread(conn, "Edit", "user", "user")?;
            let other = create_thread(conn, "Other", "user", "user")?;
            add_message(conn, &t.thread_id, "user", "keep")?;
            let from = add_message(conn, &t.thread_id, "user", "edit me")?;
            add_message(conn, &t.thread_id, "assistant", "old reply")?;
            add_message(conn, &other.thread_id, "user", "untouched")?;

            assert_eq!(
                delete_messages_from(conn, &other.thread_id, &from.message_id)?,
                0
            );
            assert_eq!(
                delete_messages_from(conn, &t.thread_id, &from.message_id)?,
                2
            );
            let left: Vec<_> = get_messages(conn, &t.thread_id, 10)?
                .into_iter()
                .map(|m| m.content)
                .collect();
            assert_eq!(left, vec!["keep"]);
            let thread = get_thread(conn, &t.thread_id)?.unwrap();
            assert_eq!(thread.last_message_preview.as_deref(), Some("keep"));
            assert_eq!(get_messages(conn, &other.thread_id, 10)?.len(), 1);
            Ok(())
        })
    }

    #[test]
    fn mentions_search_every_thread_including_archived() -> Result<()> {
        let db = Database::open_memory()?;
        db.with_conn(|conn| {
            let t = create_thread(conn, "Old", "user", "user")?;
            add_message(conn, &t.thread_id, "user", "see _media/web/d/1-0-a.png")?;
            archive_thread(conn, &t.thread_id)?;
            assert!(any_message_mentions(conn, "_media/web/d/1-0-a.png")?);
            assert!(!any_message_mentions(conn, "_media/web/d/2-0-b.png")?);
            Ok(())
        })
    }

    #[test]
    fn messages_cascade_delete_with_thread() -> Result<()> {
        let db = Database::open_memory()?;
        db.with_conn(|conn| {
            let t = create_thread(conn, "Temp", "user", "user")?;
            add_message(conn, &t.thread_id, "user", "msg")?;

            conn.execute(
                "DELETE FROM chat_threads WHERE thread_id = ?1",
                params![t.thread_id],
            )?;

            let msgs = get_messages(conn, &t.thread_id, 10)?;
            assert!(msgs.is_empty(), "cascade delete should remove messages");
            Ok(())
        })
    }

    #[test]
    fn archive_thread_hides_from_list() -> Result<()> {
        let db = Database::open_memory()?;
        db.with_conn(|conn| {
            let t = create_thread(conn, "Archive me", "user", "user")?;
            archive_thread(conn, &t.thread_id)?;

            let thread = get_thread(conn, &t.thread_id)?.unwrap();
            assert_eq!(thread.status, "archived");

            let active = list_threads(conn, 10, 0, None)?;
            assert!(active.is_empty());
            Ok(())
        })
    }

    #[test]
    fn create_thread_defaults_to_web_platform() -> Result<()> {
        let db = Database::open_memory()?;
        db.with_conn(|conn| {
            let t = create_thread(conn, "Native chat", "user", "user")?;
            assert_eq!(t.platform, "web");
            assert!(t.external_id.is_none());
            Ok(())
        })
    }

    #[test]
    fn find_or_create_platform_thread_is_idempotent() -> Result<()> {
        let db = Database::open_memory()?;
        db.with_conn(|conn| {
            let t1 = find_or_create_platform_thread(conn, "telegram", "12345", "Telegram: Alice")?;
            let t2 = find_or_create_platform_thread(conn, "telegram", "12345", "Telegram: Alice")?;
            assert_eq!(t1.thread_id, t2.thread_id);
            assert_eq!(t1.platform, "telegram");
            assert_eq!(t1.external_id.as_deref(), Some("12345"));
            Ok(())
        })
    }

    #[test]
    fn find_or_create_platform_thread_no_cross_platform_collision() -> Result<()> {
        let db = Database::open_memory()?;
        db.with_conn(|conn| {
            let telegram = find_or_create_platform_thread(conn, "telegram", "1", "T")?;
            let discord = find_or_create_platform_thread(conn, "discord", "1", "D")?;
            assert_ne!(telegram.thread_id, discord.thread_id);
            Ok(())
        })
    }

    #[test]
    fn list_threads_filters_by_platform() -> Result<()> {
        let db = Database::open_memory()?;
        db.with_conn(|conn| {
            create_thread(conn, "Native", "user", "user")?;
            find_or_create_platform_thread(conn, "telegram", "1", "TG chat")?;
            find_or_create_platform_thread(conn, "discord", "1", "DC channel")?;

            let telegram_only = list_threads(conn, 10, 0, Some("telegram"))?;
            assert_eq!(telegram_only.len(), 1);
            assert_eq!(telegram_only[0].platform, "telegram");

            let all = list_threads(conn, 10, 0, None)?;
            assert_eq!(all.len(), 3);
            Ok(())
        })
    }

    #[test]
    fn list_threads_orders_by_recent_activity_and_stable_tie_break() -> Result<()> {
        let db = Database::open_memory()?;
        db.with_conn(|conn| {
            // Seed two threads with identical updated_at and created_at timestamps.
            let now = "2026-09-28T12:00:00Z";
            conn.execute(
                "INSERT INTO chat_threads (thread_id, title, thread_type, initiated_by, status, created_at, updated_at)
                 VALUES ('thread-aaa', 'Alpha', 'chat', 'user', 'active', ?1, ?1)",
                params![now],
            )?;
            conn.execute(
                "INSERT INTO chat_threads (thread_id, title, thread_type, initiated_by, status, created_at, updated_at)
                 VALUES ('thread-zzz', 'Zulu', 'chat', 'user', 'active', ?1, ?1)",
                params![now],
            )?;

            // Tie-break: updated_at and created_at match, so thread_id DESC dictates 'thread-zzz' before 'thread-aaa'
            let threads = list_threads(conn, 10, 0, None)?;
            assert_eq!(threads.len(), 2);
            assert_eq!(threads[0].thread_id, "thread-zzz");
            assert_eq!(threads[1].thread_id, "thread-aaa");

            // Adding a message to 'thread-aaa' records meaningful activity: updated_at becomes newer
            add_message(conn, "thread-aaa", "user", "Hello Alpha")?;
            let reordered = list_threads(conn, 10, 0, None)?;
            assert_eq!(reordered[0].thread_id, "thread-aaa");
            assert_eq!(reordered[1].thread_id, "thread-zzz");

            // Adding a message to 'thread-zzz' puts it back at the top
            add_message(conn, "thread-zzz", "assistant", "Hello Zulu")?;
            let reordered2 = list_threads(conn, 10, 0, None)?;
            assert_eq!(reordered2[0].thread_id, "thread-zzz");
            assert_eq!(reordered2[1].thread_id, "thread-aaa");

            Ok(())
        })
    }

    fn thread_of(n: usize) -> (Connection, String, Vec<String>) {
        let conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&conn).unwrap();
        let t = create_thread(&conn, "t", "user", "user").unwrap().thread_id;
        let ids = (0..n)
            .map(|i| {
                add_message(&conn, &t, "user", &format!("message {i}"))
                    .unwrap()
                    .message_id
            })
            .collect();
        (conn, t, ids)
    }

    #[test]
    fn a_window_around_a_message_holds_its_neighbours_and_says_where_more_lies() {
        let (conn, t, ids) = thread_of(10);
        let w = messages_around(&conn, &t, &ids[5], 2, 3).unwrap().unwrap();
        let got: Vec<&str> = w
            .messages
            .iter()
            .map(|m| m.message.message_id.as_str())
            .collect();
        assert_eq!(got, [&ids[3], &ids[4], &ids[5], &ids[6], &ids[7], &ids[8]]);
        assert!(w.has_older && w.has_newer);

        // An exact fit at either end is not "more".
        let w = messages_around(&conn, &t, &ids[1], 1, 8).unwrap().unwrap();
        assert!(
            !w.has_older,
            "one older message was asked for and that is all there is"
        );
        assert!(!w.has_newer && w.messages.len() == 10);

        let w = messages_around(&conn, &t, &ids[9], 0, 5).unwrap().unwrap();
        assert_eq!(w.messages.len(), 1);
        assert!(w.has_older && !w.has_newer);
    }

    #[test]
    fn a_window_for_a_message_in_another_chat_or_none_is_refused() {
        let (conn, t, ids) = thread_of(3);
        let other = create_thread(&conn, "o", "user", "user").unwrap().thread_id;
        assert!(
            messages_around(&conn, &other, &ids[1], 1, 1)
                .unwrap()
                .is_none()
        );
        assert!(messages_around(&conn, &t, "nope", 1, 1).unwrap().is_none());
        // Negative sizes are treated as zero rather than panicking.
        let w = messages_around(&conn, &t, &ids[1], -4, -4)
            .unwrap()
            .unwrap();
        assert_eq!(w.messages.len(), 1);
    }

    #[test]
    fn paging_forward_from_a_message_returns_the_next_ones_oldest_first() {
        let (conn, t, ids) = thread_of(6);
        let page = get_messages_after(&conn, &t, &ids[2], 2).unwrap();
        let got: Vec<&str> = page.iter().map(|m| m.message.message_id.as_str()).collect();
        assert_eq!(got, [&ids[3], &ids[4]]);
        assert!(
            get_messages_after(&conn, &t, &ids[5], 5)
                .unwrap()
                .is_empty()
        );
        assert!(get_messages_after(&conn, &t, "nope", 5).unwrap().is_empty());
    }
}

#[cfg(test)]
#[path = "chat/main_thread_tests.rs"]
mod main_thread_tests;
