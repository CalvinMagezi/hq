//! `find`: one question over everything HQ keeps (notes, tasks, topics, past chats and what other
//! agents reported on their work), best first, in one small answer that says where to read more.
//!
//! Ranking is by how many of the words a hit holds, its place in its own source's order, how
//! recent it is, and whether it is tied to the thing the caller is working on (`near`, or the
//! topic the owner is in). Scores from different sources are never compared directly.
//!
//! The answer must stay safe to read without marking the chat as holding outside text, so chat
//! words are quoted only when they are the owner's own or a reply that read nothing outside. Other
//! chat hits are pointers. Note hits carry `path`, which the governance layer checks itself.

use hq_db::sections::{SectionIndex, Strength};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_db::chat_search::{self, Filters};
use hq_db::{Database, chat_snippet, connections, thread_folds, topics};
use hq_tool_api::registry::{HqTool, ToolPolicy};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};

use crate::topic_find;
use crate::vault::QueryEmbedder;

/// Set by the MCP gateway only: the source tools this caller's key may not call, so `find` does not
/// read them for it. Stripped from whatever a caller sends.
pub const WITHHELD_ARG: &str = "_hq_withheld";

/// The tools whose reading `find` does for a caller.
pub const SOURCE_TOOLS: [&str; 6] = [
    "vault_search",
    "task_list",
    "task_get",
    "task_comment_list",
    "topic_read",
    "session_search",
];

const DEFAULT_LIMIT: usize = 10;
const MAX_LIMIT: usize = 30;
/// Candidates read from each source before ranking.
const POOL: usize = 12;
/// Most hits of one kind, so one busy source cannot fill the answer.
const PER_KIND: usize = 5;
/// Most notes kept that hold none of the words and were found by meaning alone.
const MEANING_ONLY: usize = 2;
/// Characters of text one hit shows.
const HIT_CHARS: usize = 160;
/// A hit this good means weak ones are dropped, and how weak that is.
const STRONG: f64 = 0.6;
const WEAK: f64 = 0.34;
/// Days for the weight of recency to halve.
const HALF_LIFE_DAYS: f64 = 45.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Note,
    Task,
    Topic,
    Chat,
    Summary,
    Work,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Note => "note",
            Kind::Task => "task",
            Kind::Topic => "topic",
            Kind::Chat => "chat",
            Kind::Summary => "summary",
            Kind::Work => "work",
        }
    }

    fn how_to_open(self) -> &'static str {
        match self {
            Kind::Note => "vault_read path",
            Kind::Task | Kind::Work => "task_get id",
            Kind::Topic => "topic_read topic",
            Kind::Chat | Kind::Summary => "history_restore ref",
        }
    }
}

struct Hit {
    kind: Kind,
    /// What ties are matched on: `note:<path>`, `task:<display id>` or `topic:<tag>`.
    keys: Vec<String>,
    words: f64,
    title_words: f64,
    place: usize,
    age_days: Option<f64>,
    /// Lowers a hit that says less than its kind usually does.
    weight: f64,
    body: Map<String, Value>,
}

impl Hit {
    fn new(kind: Kind, place: usize, body: Value) -> Self {
        let body = match body {
            Value::Object(map) => map,
            _ => Map::new(),
        };
        Self {
            kind,
            keys: Vec::new(),
            words: 0.0,
            title_words: 0.0,
            place,
            age_days: None,
            weight: 1.0,
            body,
        }
    }

    fn tied(&self, ties: &HashSet<String>) -> bool {
        self.keys.iter().any(|k| ties.contains(k))
    }

    fn score(&self, ties: &HashSet<String>) -> f64 {
        let recency = self
            .age_days
            .map_or(0.25, |d| 0.5f64.powf(d.max(0.0) / HALF_LIFE_DAYS));
        let base = 0.50 * self.words
            + 0.20 * self.title_words
            + 0.15 / (1.0 + self.place as f64)
            + 0.10 * recency;
        base * self.weight + if self.tied(ties) { 0.5 } else { 0.0 }
    }

    /// Dates it, both for the ranking and for the reader.
    fn at(&mut self, stamp: &str) {
        let Some(day) = stamp.get(..10) else { return };
        if let Ok(date) = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d") {
            let age = chrono::Utc::now().date_naive() - date;
            self.age_days = Some(age.num_days() as f64);
            self.body.insert("when".into(), json!(day));
        }
    }
}

/// Which sources one call reads.
#[derive(Debug, Clone, Copy)]
struct Sources {
    notes: bool,
    tasks: bool,
    checkpoints: bool,
    comments: bool,
    topics: bool,
    chat: bool,
}

impl Sources {
    /// What was asked for with `kinds`, less what the caller's key may not read.
    fn of(args: &Value) -> Result<Self> {
        let list = |key: &str| -> Vec<&str> {
            args.get(key)
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default()
        };
        let asked = list("kinds");
        if let Some(bad) = asked
            .iter()
            .find(|k| !["notes", "tasks", "topics", "chat", "work"].contains(*k))
        {
            bail!("unknown kind {bad}: use notes, tasks, topics, chat or work");
        }
        let held = list(WITHHELD_ARG);
        let wanted = |kind: &str, tool: &str| {
            (asked.is_empty() || asked.contains(&kind)) && !held.contains(&tool)
        };
        Ok(Self {
            notes: wanted("notes", "vault_search"),
            tasks: wanted("tasks", "task_list"),
            checkpoints: wanted("work", "task_get"),
            comments: wanted("work", "task_comment_list"),
            topics: wanted("topics", "topic_read"),
            chat: wanted("chat", "session_search"),
        })
    }
}

pub struct FindTool {
    db: Arc<Database>,
    embedder: Option<(QueryEmbedder, String)>,
    /// The chat the call came from, when a chat made it.
    chat: Option<String>,
    /// The section index of the vault, when this tool knows where the vault is.
    sections: Option<SectionIndex>,
}

impl FindTool {
    /// Meaning is used only when the owner chose on-device embeddings, so a lookup never becomes a
    /// paid network call.
    pub fn new(db: Arc<Database>) -> Self {
        Self {
            db,
            embedder: crate::vault::configured_query_embedder(),
            chat: None,
            sections: None,
        }
    }

    /// Answer note hits from the section index of the vault at `vault`, once it is built.
    pub fn with_vault(mut self, vault: &std::path::Path) -> Self {
        self.sections = Some(SectionIndex::of_vault(vault));
        self
    }

    /// Ties go to the topic of the chat the call came from, when that is a topic's own chat.
    pub fn in_chat(mut self, chat: Option<String>) -> Self {
        self.chat = chat;
        self
    }

    async fn run(&self, args: &Value) -> Result<Value> {
        let text = |k: &str| {
            args.get(k)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        };
        let Some(query) = text("query") else {
            bail!("missing required parameter: query");
        };
        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .map_or(DEFAULT_LIMIT, |n| n as usize)
            .clamp(1, MAX_LIMIT);
        let sources = Sources::of(args)?;
        // The owner's switch, else the config key: the answer `topic_read` gives, without
        // reaching up a layer for it.
        let topics_on = hq_db::owner_prefs::topics_on(
            &self.db,
            hq_core::config::HqConfig::load_cached()
                .map(|c| c.topics.enabled)
                .unwrap_or(false),
        );

        let vector = match &self.embedder {
            Some((embed, model)) => match embed(query.to_string()).await {
                Ok(v) => Some((v, model.clone())),
                Err(e) => {
                    tracing::debug!("find: no meaning for the words: {e:#}");
                    None
                }
            },
            None => None,
        };
        let found_topics = if sources.topics && topics_on {
            topic_find::find(&self.db, self.embedder.as_ref(), query, PER_KIND).await?
        } else {
            Vec::new()
        };

        let near = text("near");
        let outside = crate::tasks::is_outside_agent(args);
        self.db.with_conn(|conn| {
            let mut note = None;
            let mut ties = HashSet::new();
            match near {
                Some(n) => {
                    if !ties_of(conn, n, sources, &mut ties)? {
                        note = Some(format!("nothing called {n}, so near was ignored"));
                    }
                }
                // With nothing named, the topic the owner is in is the work at hand.
                None if topics_on && sources.topics && !outside => {
                    if let Some(tag) = topic_in_front(conn, self.chat.as_deref())? {
                        ties_of(conn, &format!("#{tag}"), sources, &mut ties)?;
                    }
                }
                None => {}
            }

            let mut hits = Vec::new();
            let mut matched = None;
            if sources.notes {
                let meaning = vector.as_ref().map(|(v, m)| (v.as_slice(), m.as_str()));
                matched = notes(conn, query, meaning, self.sections.as_ref(), &mut hits)?;
            }
            if sources.tasks {
                tasks(conn, query, &mut hits)?;
            }
            for (place, found) in found_topics.iter().enumerate() {
                topic(conn, query, place, &found.topic, &mut hits)?;
            }
            if sources.chat {
                chat(conn, query, &mut hits)?;
            }
            for (place, report) in
                hq_db::tasks::search_work(conn, query, sources.checkpoints, sources.comments, POOL)?
                    .into_iter()
                    .enumerate()
            {
                work(query, place, report, &mut hits);
            }

            let mut out = answer(rank(hits, &ties, limit));
            if let Some(strength) = matched {
                out["note_match"] = json!(strength.as_str());
            }
            if let Some(note) = note {
                out["note"] = json!(note);
            }
            Ok(out)
        })
    }
}

/// The tag of the topic the owner is in right now, as seen from `chat`.
fn topic_in_front(conn: &Connection, chat: Option<&str>) -> Result<Option<String>> {
    let Some(front) = topics::chat::front_thread(conn, chat)? else {
        return Ok(None);
    };
    Ok(topics::work::topic_in_front(conn, &front, chrono::Utc::now())?.map(|t| t.tag))
}

/// Adds what is recorded as belonging with `near` (a `#tag`, a note path or a task id). `false`
/// when there is no such thing.
fn ties_of(
    conn: &Connection,
    near: &str,
    sources: Sources,
    ties: &mut HashSet<String>,
) -> Result<bool> {
    if let Some(tag) = near.strip_prefix('#') {
        if !sources.topics {
            return Ok(false);
        }
        let Some(around) = connections::around_topic(conn, tag)? else {
            return Ok(false);
        };
        ties.insert(format!("topic:{}", around.tag));
        ties.extend(around.notes.iter().map(|n| format!("note:{}", n.path)));
        ties.extend(around.tasks.iter().map(|t| format!("task:{}", t.task)));
        return Ok(true);
    }
    if near.ends_with(".md") {
        ties.insert(format!("note:{near}"));
        for t in connections::tasks_of_note(conn, near, "")? {
            ties.insert(format!("task:{}", t.task));
        }
        for t in connections::topics_of_note(conn, near)? {
            ties.insert(format!("topic:{}", t.tag));
        }
        return Ok(true);
    }
    let Some(around) = connections::around_task(conn, near)? else {
        return Ok(false);
    };
    ties.insert(format!("task:{}", around.task));
    ties.extend(around.notes.iter().map(|n| format!("note:{}", n.path)));
    ties.extend(around.tasks.iter().map(|t| format!("task:{}", t.task)));
    ties.extend(around.topics.iter().map(|t| format!("topic:{}", t.tag)));
    Ok(true)
}

/// One line of at most [`HIT_CHARS`] around where the words are.
fn line(text: &str, query: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    chat_snippet::excerpt(&flat, query, HIT_CHARS).0
}

fn notes(
    conn: &Connection,
    query: &str,
    meaning: Option<(&[f32], &str)>,
    index: Option<&SectionIndex>,
    hits: &mut Vec<Hit>,
) -> Result<Option<Strength>> {
    let by_section = match index.map(|i| i.ready(conn)) {
        Some(Ok(Some(sections))) => Some(hq_db::sections::search(&sections, query, POOL * 2)?),
        Some(Err(e)) => {
            tracing::warn!("find: section index unreadable: {e:#}");
            None
        }
        _ => None,
    };
    let found = match &by_section {
        Some(sections) => {
            let by_meaning = match meaning {
                Some((vector, model)) => {
                    hq_db::search::semantic_search(conn, vector, model, POOL * 2)?
                }
                None => Vec::new(),
            };
            hq_db::sections::results(conn, query, sections, by_meaning, POOL)?
        }
        // Without meaning, `hybrid_search` keeps only notes that hold every word when any does.
        None => match meaning {
            Some(_) => hq_db::search::hybrid_search(conn, query, meaning, POOL)?,
            None => hq_db::search::keyword_search_wide(conn, query, POOL)?,
        },
    };
    let section_of = |path: &str| by_section.as_ref()?.iter().find(|s| s.path == path);
    let strength = by_section.as_ref().map(|_| {
        let shown: Vec<_> = found
            .iter()
            .take(3)
            .filter_map(|r| section_of(&r.note_path).cloned())
            .collect();
        hq_db::sections::strength(&shown)
    });
    for (place, r) in found.into_iter().enumerate() {
        let snippet = r.snippet.replace("<mark>", "").replace("</mark>", "");
        let mut body = json!({"path": r.note_path, "text": line(&snippet, query)});
        if let Some(found) = section_of(&r.note_path).filter(|s| s.start_line > 0) {
            body["lines"] = json!(format!("{}-{}", found.start_line, found.end_line));
        }
        let mut hit = Hit::new(Kind::Note, place, body);
        // Judged on the whole note: a 30-word snippet made a note look like a worse answer than
        // a task, which is scored on all it says.
        let body: Option<String> = conn
            .query_row(
                "SELECT f.content FROM notes_fts_rows r JOIN notes_fts f ON f.rowid = r.fts_rowid
                  WHERE r.path = ?1",
                params![r.note_path],
                |row| row.get(0),
            )
            .optional()?;
        let body = body.as_deref().unwrap_or(&snippet);
        hit.words = chat_snippet::coverage(&format!("{} {body}", r.title), query);
        hit.title_words = chat_snippet::coverage(&r.title, query);
        hit.keys.push(format!("note:{}", r.note_path));
        if hq_db::search::is_background(&r.note_path) {
            hit.weight = 0.6;
        }
        let mtime: Option<i64> = conn
            .query_row(
                "SELECT mtime FROM note_index WHERE path = ?1",
                params![r.note_path],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(at) = mtime.and_then(|s| chrono::DateTime::from_timestamp(s, 0)) {
            hit.at(&at.format("%Y-%m-%d").to_string());
            if let Some(mark) = crate::vault::freshness_mark(&r.note_path, &r.title, at) {
                hit.body.insert("freshness".into(), mark);
            }
        }
        hits.push(hit);
    }
    Ok(strength)
}

fn tasks(conn: &Connection, query: &str, hits: &mut Vec<Hit>) -> Result<()> {
    let filter = hq_db::tasks::TaskFilter::default();
    let found = hq_db::tasks::search_any_word(conn, &filter, query)?;
    for (place, (task, _)) in found.into_iter().take(POOL).enumerate() {
        let mut body = json!({
            "id": task.display_id,
            "title": task.title,
            "status": task.status.as_str(),
        });
        // A task made from mail or a meeting holds outside words until the owner lifts the mark.
        let about = if hq_db::tasks::is_origin_tainted(conn, &task.id)? {
            String::new()
        } else {
            line(&task.description, query)
        };
        if !about.is_empty() {
            body["text"] = json!(about);
        }
        let mut hit = Hit::new(Kind::Task, place, body);
        hit.words = chat_snippet::coverage(&format!("{} {}", task.title, task.description), query);
        hit.title_words = chat_snippet::coverage(&task.title, query);
        hit.keys.push(format!("task:{}", task.display_id));
        hit.at(&task.updated_at);
        hits.push(hit);
    }
    Ok(())
}

fn topic(
    conn: &Connection,
    query: &str,
    place: usize,
    row: &topics::store::TopicRow,
    hits: &mut Vec<Hit>,
) -> Result<()> {
    let Some(shown) = topic_find::shown(conn, row)? else {
        return Ok(());
    };
    let name = shown["name"].as_str().unwrap_or_default().to_string();
    let stands = shown["where_it_stands"].as_str().unwrap_or_default();
    let mut body = json!({"topic": shown["topic"], "title": name});
    if !stands.is_empty() {
        body["text"] = json!(line(stands, query));
    }
    let mut hit = Hit::new(Kind::Topic, place, body);
    // Topic search has already judged it, by meaning or by what was said inside, so it counts as
    // holding some of the words even when its name shows none.
    hit.words = chat_snippet::coverage(&format!("{name} {stands} {}", row.tag), query).max(0.4);
    hit.title_words = chat_snippet::coverage(&format!("{name} {}", row.tag), query);
    hit.keys.push(format!("topic:{}", row.tag));
    hit.at(&row.last_activity_at);
    hits.push(hit);
    Ok(())
}

/// Who wrote a stored message, and whether its words may be quoted without outside text coming
/// with them.
fn said(
    conn: &Connection,
    message_id: &str,
    role: &str,
    content: &str,
) -> Result<(&'static str, bool)> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT meta FROM chat_messages WHERE message_id = ?1",
            params![message_id],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    let meta: Option<Value> = raw.as_deref().and_then(|r| serde_json::from_str(r).ok());
    let unreadable = raw.is_some() && meta.is_none();
    let field = |k: &str| meta.as_ref().and_then(|m| m.get(k));
    let source = field("source")
        .and_then(|s| s.get("kind"))
        .and_then(Value::as_str);
    let by = match (role, source) {
        ("user", Some("mcp")) => "another agent",
        // A prompt HQ wrote into a topic chat.
        ("user", Some("hq")) => "hq",
        ("user", _) => "owner",
        _ => "hq",
    };
    // An owner message that brought in a file, a passage, the screen or a forward carries the
    // `outside` mark (`hq_agent::fold::OUTSIDE_KEY`). One saved before the mark shows the blocks.
    let brought_in = field("outside").is_some()
        || content.contains("<<<UNTRUSTED_SOURCE_DATA>>>")
        || content.contains("<hq-attachments>");
    let clean = !unreadable
        && !brought_in
        && match role {
            "user" => source != Some("mcp"),
            // A reply with no stamp was saved before replies were stamped: nobody knows what
            // it read.
            _ => {
                field("taint").is_some_and(Value::is_null)
                    || field(hq_db::chat::REPLY_REVIEWED_KEY)
                        .is_some_and(|v| v.as_bool() == Some(true) || v.is_string())
            }
        };
    Ok((by, clean))
}

fn chat(conn: &Connection, query: &str, hits: &mut Vec<Hit>) -> Result<()> {
    let filters = Filters {
        include_private: false,
        limit: POOL as i64,
        ..Default::default()
    };
    let mut folded = HashSet::new();
    let found = chat_search::search_messages(conn, query, &filters)?;
    for (place, h) in found.into_iter().enumerate() {
        let m = &h.message;
        let (by, clean) = said(conn, &m.message_id, &m.role, &m.content)?;
        let mut body = json!({"ref": h.message_ref, "by": by});
        if clean {
            body["text"] = json!(line(&m.content, query));
        } else {
            body["text"] = json!("(read outside text, open to see it)");
        }
        let mut hit = Hit::new(Kind::Chat, place, body);
        hit.words = chat_snippet::coverage(&m.content, query);
        if !clean {
            hit.weight = 0.8;
        }
        if let Some(tag) = topics::store::topic_of_message(conn, &m.message_id)?.map(|t| t.tag) {
            hit.keys.push(format!("topic:{tag}"));
        }
        hit.at(&m.created_at);
        folded.extend(h.folded_into);
        hits.push(hit);
    }
    for (place, s) in chat_search::search_folds(conn, query, &filters)?
        .into_iter()
        .enumerate()
    {
        // The messages themselves are already in the answer.
        if folded.contains(&s.fold_ref) {
            continue;
        }
        let block = thread_folds::find_by_ref(conn, Some(&s.thread_id), &s.fold_ref)?;
        let Some(block) = block else { continue };
        let body = if block.tainted {
            json!({"ref": s.fold_ref, "text": "(read outside text, open to see it)"})
        } else {
            json!({"ref": s.fold_ref, "text": line(&s.summary, query)})
        };
        let mut hit = Hit::new(Kind::Summary, place, body);
        hit.words = chat_snippet::coverage(&s.summary, query);
        hit.weight = if block.tainted { 0.7 } else { 0.85 };
        hit.at(&block.created_at);
        hits.push(hit);
    }
    Ok(())
}

fn work(query: &str, place: usize, report: hq_db::tasks::WorkReport, hits: &mut Vec<Hit>) {
    let body = json!({
        "id": report.task,
        "title": report.title,
        "by": report.by,
        "text": line(&report.text, query),
    });
    let mut hit = Hit::new(Kind::Work, place, body);
    hit.words = chat_snippet::coverage(&format!("{} {}", report.title, report.text), query);
    hit.title_words = chat_snippet::coverage(&report.title, query);
    hit.keys.push(format!("task:{}", report.task));
    hit.weight = 0.95;
    hit.at(&report.at);
    hits.push(hit);
}

/// Best first, with weak and repeated kinds left out.
fn rank(mut hits: Vec<Hit>, ties: &HashSet<String>, limit: usize) -> Vec<Hit> {
    let strong = hits.iter().any(|h| h.words >= STRONG);
    let held = hits.iter().filter(|h| h.words > 0.0).count();
    hits.sort_by(|a, b| b.score(ties).total_cmp(&a.score(ties)));
    let mut per_kind: HashMap<Kind, usize> = HashMap::new();
    let mut by_meaning = 0;
    hits.retain(|h| {
        if !h.tied(ties) {
            // A note can be about the words without holding one. A couple are worth showing
            // when little else was found.
            if h.words == 0.0 {
                if h.kind != Kind::Note || held >= PER_KIND || by_meaning >= MEANING_ONLY {
                    return false;
                }
                by_meaning += 1;
            } else if strong && h.words < WEAK {
                return false;
            }
        }
        let n = per_kind.entry(h.kind).or_default();
        *n += 1;
        *n <= PER_KIND
    });
    hits.truncate(limit);
    hits
}

fn answer(hits: Vec<Hit>) -> Value {
    if hits.is_empty() {
        return json!({"hits": [], "count": 0, "note": "nothing matched: try fewer or other words"});
    }
    let mut open = Map::new();
    let shown: Vec<Value> = hits
        .into_iter()
        .map(|h| {
            open.insert(h.kind.name().to_string(), json!(h.kind.how_to_open()));
            let mut body = h.body;
            body.insert("kind".into(), json!(h.kind.name()));
            Value::Object(body)
        })
        .collect();
    json!({"count": shown.len(), "hits": shown, "open": open})
}

#[async_trait]
impl HqTool for FindTool {
    fn name(&self) -> &str {
        "find"
    }

    fn description(&self) -> &str {
        "Search notes, tasks, topics, chats and reports at once."
    }

    fn behavioral_prompt(&self) -> Option<&str> {
        Some(
            "To look something up when you do not know where it is kept, call find once before \
             trying one source at a time. Pass near (the task, note or #topic you are working on) \
             so tied things come first.",
        )
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "query": {"type": "string"},
                "near": {"type": "string", "description": "Task id, note or #topic."},
                "kinds": {
                    "type": "array",
                    "items": {"type": "string", "enum": ["notes", "tasks", "topics", "chat", "work"]}
                },
                "limit": {"type": "integer"}
            },
            "required": ["query"]
        })
    }

    fn checks_arguments(&self) -> bool {
        // The schema lists every argument `execute` reads.
        true
    }

    fn tool_policy(&self) -> ToolPolicy {
        ToolPolicy::Weak
    }

    fn category(&self) -> &str {
        "vault"
    }

    fn search_hint(&self) -> Option<&str> {
        Some("look for anything across notes, tasks, topics, chats and agent work at once")
    }

    fn is_read_only(&self) -> bool {
        true
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        self.run(&args).await
    }
}

#[cfg(test)]
mod tests;
