//! What the owner does to topics: fold, rename, merge, move, keep open, remove, bring back, undo.
//!
//! Every action is one transaction. It copies the rows it may change first ([`snapshot`]), makes the
//! change, and writes a `topic_events` row holding the copy, so Undo is exact and the event id is
//! the revision clients sync on. No action deletes or edits a chat message.

use std::collections::{BTreeMap, BTreeSet};

use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::snapshot::{self, Scope, Snapshot};
use super::store::{self, NameSource, TopicRow};
use super::wire::{Target, TopicState};

/// Who did it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Actor {
    Owner,
    Job,
    Hq,
}

impl Actor {
    /// The `topic_folds.folded_by` word: a background job folds on idleness.
    fn folded_by(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Job => "idle",
            Self::Hq => "hq",
        }
    }

    /// Whose name a topic this actor makes carries: HQ's own never reaches a model (`trust`).
    fn name_source(self) -> NameSource {
        match self {
            Self::Hq => NameSource::Hq,
            Self::Owner | Self::Job => NameSource::Owner,
        }
    }

    /// The `topic_messages.source` of a message this actor files: a model's choice is weaker than
    /// the owner's, so a rule may still move it.
    fn assigns_as(self) -> &'static str {
        match self {
            Self::Hq => "classifier",
            Self::Owner | Self::Job => "owner",
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Job => "job",
            Self::Hq => "hq",
        }
    }
}

/// Why an action was refused. `code` is the word the route answers.
#[derive(Debug)]
pub enum ActionError {
    UnknownTopic,
    UnknownMessage,
    UnknownEvent,
    BadName,
    BadMessages,
    BadTarget,
    /// A note path or folder path that is not a note or folder under `Notebooks/`.
    BadPath,
    /// A note the vault does not hold.
    UnknownNote,
    SameTopic,
    NotSettled,
    /// Settle on a topic that is not open (already settled).
    NotOpen,
    /// Unfold on a topic with nothing folded.
    NotFolded,
    /// A later action touched the same topics, so Undo would undo more than asked.
    Changed,
    AlreadyUndone,
    Db(anyhow::Error),
}

impl ActionError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::UnknownTopic => "unknown_topic",
            Self::UnknownMessage => "unknown_message",
            Self::UnknownEvent => "unknown_event",
            Self::BadName => "bad_name",
            Self::BadMessages => "bad_messages",
            Self::BadTarget => "bad_target",
            Self::BadPath => "bad_path",
            Self::UnknownNote => "unknown_note",
            Self::SameTopic => "same_topic",
            Self::NotSettled => "not_settled",
            Self::NotOpen => "not_open",
            Self::NotFolded => "not_folded",
            Self::Changed => "changed",
            Self::AlreadyUndone => "already_undone",
            Self::Db(_) => "internal",
        }
    }
}

impl<E: Into<anyhow::Error>> From<E> for ActionError {
    fn from(e: E) -> Self {
        Self::Db(e.into())
    }
}

pub(super) type Result<T> = std::result::Result<T, ActionError>;

/// What an action did, for the answer.
#[derive(Debug)]
pub struct Outcome {
    /// The event Undo takes. `None` when nothing changed (a rename to the same name).
    pub event_id: Option<i64>,
    /// The topics it changed, as they are now; merged and removed ones are left out.
    pub topics: Vec<TopicRow>,
    pub fold_id: Option<String>,
    /// This was a retry of an action already done (`client_op_id`): nothing ran again.
    pub replay: bool,
}

/// The call's context.
#[derive(Debug, Clone, Copy)]
pub struct Ctx<'a> {
    pub actor: Actor,
    pub op: Option<&'a str>,
}

impl<'a> Ctx<'a> {
    pub fn owner(op: Option<&'a str>) -> Self {
        Self {
            actor: Actor::Owner,
            op,
        }
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct Detail {
    pub(super) snapshot: Snapshot,
    /// Topics the action made; Undo deletes them.
    pub(super) created: Vec<String>,
    pub(super) fold_id: Option<String>,
}

pub(super) fn now() -> String {
    Utc::now().to_rfc3339()
}

/// An earlier run of the same `client_op_id`, as an outcome.
pub(super) fn replay(conn: &Connection, op: Option<&str>) -> Result<Option<Outcome>> {
    let Some(op) = op else { return Ok(None) };
    let found: Option<(i64, String, String)> = conn
        .query_row(
            "SELECT id, topic_ids, detail FROM topic_events WHERE client_op_id = ?1",
            params![op],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((id, topic_ids, detail)) = found else {
        return Ok(None);
    };
    let ids: Vec<String> = serde_json::from_str(&topic_ids).unwrap_or_default();
    let detail: Option<Detail> = serde_json::from_str(&detail).ok();
    Ok(Some(Outcome {
        event_id: Some(id),
        topics: live_topics(conn, &ids)?,
        fold_id: detail.and_then(|d| d.fold_id),
        replay: true,
    }))
}

pub(super) fn live_topics(conn: &Connection, ids: &[String]) -> Result<Vec<TopicRow>> {
    let mut out = Vec::new();
    for id in ids {
        if let Some(t) = store::get(conn, id)?
            && t.merged_into.is_none()
            && t.removed_at.is_none()
        {
            out.push(t);
        }
    }
    Ok(out)
}

/// Writes the event and returns its id.
pub(super) fn record(
    conn: &Connection,
    thread_id: &str,
    action: &str,
    ctx: Ctx<'_>,
    topic_ids: &BTreeSet<String>,
    detail: &Detail,
) -> Result<i64> {
    let first = topic_ids.iter().next().cloned();
    conn.execute(
        "INSERT INTO topic_events (thread_id, topic_id, action, actor, topic_ids, detail, client_op_id, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            thread_id,
            first,
            action,
            ctx.actor.as_str(),
            serde_json::to_string(&topic_ids)?,
            serde_json::to_string(detail)?,
            ctx.op,
            now()
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Runs `f` in one transaction; an error rolls it all back.
pub(super) fn atomically<T>(conn: &Connection, f: impl FnOnce() -> Result<T>) -> Result<T> {
    conn.execute_batch("SAVEPOINT topic_action")?;
    match f() {
        Ok(v) => {
            conn.execute_batch("RELEASE topic_action")?;
            Ok(v)
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK TO topic_action; RELEASE topic_action");
            Err(e)
        }
    }
}

/// The main chat's id, which every topic belongs to.
pub(super) fn main_chat(conn: &Connection) -> Result<String> {
    Ok(crate::chat::main_thread(conn)?.thread_id)
}

/// A checked message: its id and the topic it is in now.
type Checked = (String, Option<String>);

/// The messages, checked: in the main chat, on the record, no repeats. Returns them with their
/// current topic (if any) and the time of the newest.
fn check_messages(
    conn: &Connection,
    thread_id: &str,
    ids: &[String],
) -> Result<(Vec<Checked>, String)> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    let mut newest = String::new();
    for id in ids {
        if !seen.insert(id.clone()) {
            continue;
        }
        let row: Option<(String, i64, Option<String>)> = conn
            .query_row(
                "SELECT m.created_at, m.off_record, tm.topic_id FROM chat_messages m
                   LEFT JOIN topic_messages tm ON tm.message_id = m.message_id
                  WHERE m.message_id = ?1 AND m.thread_id = ?2",
                params![id, thread_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        match row {
            None => return Err(ActionError::UnknownMessage),
            Some((_, off, _)) if off != 0 => return Err(ActionError::BadMessages),
            Some((at, _, topic)) => {
                if at > newest {
                    newest = at;
                }
                out.push((id.clone(), topic));
            }
        }
    }
    if out.is_empty() {
        return Err(ActionError::BadMessages);
    }
    Ok((out, newest))
}

/// A target topic, made if it is new. Returns it and whether it was made.
fn target_topic(
    conn: &Connection,
    thread_id: &str,
    target: &Target,
    created: &mut Vec<String>,
    name_source: NameSource,
) -> Result<Option<TopicRow>> {
    match target {
        Target::Loose => Ok(None),
        Target::Topic { id } => store::resolve(conn, id)?
            .map(Some)
            .ok_or(ActionError::UnknownTopic),
        Target::New { name } => {
            let name = store::clean_name(name).ok_or(ActionError::BadName)?;
            let t = store::create(conn, thread_id, &name, name_source, None)?;
            created.push(t.id.clone());
            Ok(Some(t))
        }
    }
}

fn touch(conn: &Connection, topic_id: &str, at: &str) -> Result<()> {
    conn.execute(
        "UPDATE topics SET last_activity_at = ?2 WHERE id = ?1 AND last_activity_at < ?2",
        params![topic_id, at],
    )?;
    Ok(())
}

/// Takes `messages` out of every live fold of theirs; a fold left with no member is deleted.
fn leave_folds(conn: &Connection, messages: &[String]) -> Result<()> {
    for m in messages {
        conn.execute(
            "DELETE FROM topic_fold_messages WHERE message_id = ?1
               AND fold_id IN (SELECT id FROM topic_folds WHERE undone_at IS NULL)",
            params![m],
        )?;
    }
    conn.execute(
        "DELETE FROM topic_folds WHERE undone_at IS NULL
           AND NOT EXISTS (SELECT 1 FROM topic_fold_messages WHERE fold_id = topic_folds.id)",
        [],
    )?;
    Ok(())
}

/// Folds messages into topics. Loose messages join `into`; ones already in a topic stay in it and
/// are folded with it. One fold per topic; the answer's `fold_id` is the target topic's.
pub fn fold(conn: &Connection, ids: &[String], into: &Target, ctx: Ctx<'_>) -> Result<Outcome> {
    if let Some(done) = replay(conn, ctx.op)? {
        return Ok(done);
    }
    if matches!(into, Target::Loose) {
        return Err(ActionError::BadTarget);
    }
    let thread = main_chat(conn)?;
    atomically(conn, || {
        let (messages, newest) = check_messages(conn, &thread, ids)?;
        let mut scope = Scope::default();
        for (m, topic) in &messages {
            scope.messages.insert(m.clone());
            if let Some(t) = topic {
                scope.topics.insert(t.clone());
            }
        }
        if let Target::Topic { id } = into {
            let t = store::resolve(conn, id)?.ok_or(ActionError::UnknownTopic)?;
            scope.topics.insert(t.id);
        }
        let snap = snapshot::capture(conn, &scope)?;
        let mut created = Vec::new();
        let target = target_topic(conn, &thread, into, &mut created, ctx.actor.name_source())?
            .ok_or(ActionError::BadTarget)?;
        let at = now();

        let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (m, topic) in &messages {
            let topic_id = match topic {
                Some(t) => t.clone(),
                None => {
                    conn.execute(
                        "INSERT INTO topic_messages (message_id, thread_id, topic_id, source, assigned_at)
                         VALUES (?1, ?2, ?3, ?5, ?4)",
                        params![m, thread, target.id, at, ctx.actor.assigns_as()],
                    )?;
                    target.id.clone()
                }
            };
            groups.entry(topic_id).or_default().push(m.clone());
        }
        let all: Vec<String> = messages.iter().map(|(m, _)| m.clone()).collect();
        leave_folds(conn, &all)?;
        let mut fold_id = None;
        for (topic_id, members) in &groups {
            let id = uuid::Uuid::new_v4().to_string();
            conn.execute(
                "INSERT INTO topic_folds (id, thread_id, topic_id, folded_at, folded_by) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id, thread, topic_id, at, ctx.actor.folded_by()],
            )?;
            for m in members {
                conn.execute(
                    "INSERT INTO topic_fold_messages (fold_id, message_id) VALUES (?1, ?2)",
                    params![id, m],
                )?;
            }
            touch(conn, topic_id, &newest)?;
            if *topic_id == target.id || fold_id.is_none() {
                fold_id = Some(id);
            }
        }
        let topic_ids: BTreeSet<String> = scope
            .topics
            .iter()
            .cloned()
            .chain(created.iter().cloned())
            .chain([target.id.clone()])
            .collect();
        let detail = Detail {
            snapshot: snap,
            created,
            fold_id: fold_id.clone(),
        };
        let event = record(conn, &thread, "fold", ctx, &topic_ids, &detail)?;
        Ok(Outcome {
            event_id: Some(event),
            topics: live_topics(conn, &topic_ids.into_iter().collect::<Vec<_>>())?,
            fold_id,
            replay: false,
        })
    })
}

/// Renames a topic. The new tag comes from the new name; the old one stays as an alias.
pub fn rename(conn: &Connection, topic: &str, name: &str, ctx: Ctx<'_>) -> Result<Outcome> {
    if let Some(done) = replay(conn, ctx.op)? {
        return Ok(done);
    }
    let name = store::clean_name(name).ok_or(ActionError::BadName)?;
    let t = store::resolve(conn, topic)?.ok_or(ActionError::UnknownTopic)?;
    if t.name == name {
        return Ok(Outcome {
            event_id: None,
            topics: vec![t],
            fold_id: None,
            replay: false,
        });
    }
    atomically(conn, || {
        let scope = Scope {
            topics: [t.id.clone()].into(),
            ..Scope::default()
        };
        let snap = snapshot::capture(conn, &scope)?;
        let tag = store::new_tag(conn, &name)?;
        conn.execute(
            "INSERT OR REPLACE INTO topic_tag_aliases (tag, topic_id) VALUES (?1, ?2)",
            params![t.tag, t.id],
        )?;
        conn.execute(
            "UPDATE topics SET name = ?2, tag = ?3, name_source = 'owner' WHERE id = ?1",
            params![t.id, name, tag],
        )?;
        // The old tag is an alias now, so it must not also be the topic's own tag.
        let topic_ids: BTreeSet<String> = [t.id.clone()].into();
        let detail = Detail {
            snapshot: snap,
            created: vec![],
            fold_id: None,
        };
        let event = record(conn, &t.thread_id, "rename", ctx, &topic_ids, &detail)?;
        Ok(Outcome {
            event_id: Some(event),
            topics: live_topics(conn, std::slice::from_ref(&t.id))?,
            fold_id: None,
            replay: false,
        })
    })
}

/// Merges `from` into `into`: its messages and folds move; its tag keeps resolving to `into`.
pub fn merge(conn: &Connection, from: &str, into: &str, ctx: Ctx<'_>) -> Result<Outcome> {
    if let Some(done) = replay(conn, ctx.op)? {
        return Ok(done);
    }
    let from = store::resolve(conn, from)?.ok_or(ActionError::UnknownTopic)?;
    let into = store::resolve(conn, into)?.ok_or(ActionError::UnknownTopic)?;
    if from.id == into.id {
        return Err(ActionError::SameTopic);
    }
    atomically(conn, || {
        let scope = Scope {
            topics: [from.id.clone(), into.id.clone()].into(),
            whole: [from.id.clone()].into(),
            notes: [from.id.clone(), into.id.clone()].into(),
            ..Scope::default()
        };
        let snap = snapshot::capture(conn, &scope)?;
        conn.execute(
            "UPDATE topic_messages SET topic_id = ?2 WHERE topic_id = ?1",
            params![from.id, into.id],
        )?;
        conn.execute(
            "UPDATE topic_folds SET topic_id = ?2 WHERE topic_id = ?1",
            params![from.id, into.id],
        )?;
        conn.execute(
            "UPDATE topics SET merged_into = ?2 WHERE id = ?1",
            params![from.id, into.id],
        )?;
        super::notes::carry(conn, &from.id, &into.id)?;
        touch(conn, &into.id, &from.last_activity_at)?;
        let topic_ids: BTreeSet<String> = scope.topics.clone();
        let detail = Detail {
            snapshot: snap,
            created: vec![],
            fold_id: None,
        };
        let event = record(conn, &from.thread_id, "merge", ctx, &topic_ids, &detail)?;
        Ok(Outcome {
            event_id: Some(event),
            topics: live_topics(conn, std::slice::from_ref(&into.id))?,
            fold_id: None,
            replay: false,
        })
    })
}

/// Moves messages of `topic` to another topic, a new one, or out of every topic.
pub fn move_messages(
    conn: &Connection,
    topic: &str,
    ids: &[String],
    to: &Target,
    ctx: Ctx<'_>,
) -> Result<Outcome> {
    if let Some(done) = replay(conn, ctx.op)? {
        return Ok(done);
    }
    let from = store::resolve(conn, topic)?.ok_or(ActionError::UnknownTopic)?;
    atomically(conn, || {
        let (messages, newest) = check_messages(conn, &from.thread_id, ids)?;
        if messages
            .iter()
            .any(|(_, t)| t.as_deref() != Some(from.id.as_str()))
        {
            return Err(ActionError::BadMessages);
        }
        let mut scope = Scope {
            topics: [from.id.clone()].into(),
            messages: messages.iter().map(|(m, _)| m.clone()).collect(),
            ..Scope::default()
        };
        if let Target::Topic { id } = to {
            let t = store::resolve(conn, id)?.ok_or(ActionError::UnknownTopic)?;
            if t.id == from.id {
                return Err(ActionError::SameTopic);
            }
            scope.topics.insert(t.id);
        }
        let snap = snapshot::capture(conn, &scope)?;
        let mut created = Vec::new();
        let target = target_topic(
            conn,
            &from.thread_id,
            to,
            &mut created,
            ctx.actor.name_source(),
        )?;
        let all: Vec<String> = messages.iter().map(|(m, _)| m.clone()).collect();
        leave_folds(conn, &all)?;
        for m in &all {
            match &target {
                Some(t) => {
                    conn.execute(
                        "UPDATE topic_messages SET topic_id = ?2, source = 'owner', assigned_at = ?3 WHERE message_id = ?1",
                        params![m, t.id, now()],
                    )?;
                }
                None => {
                    conn.execute(
                        "DELETE FROM topic_messages WHERE message_id = ?1",
                        params![m],
                    )?;
                }
            }
        }
        if let Some(t) = &target {
            touch(conn, &t.id, &newest)?;
        }
        let topic_ids: BTreeSet<String> = scope
            .topics
            .iter()
            .cloned()
            .chain(created.iter().cloned())
            .chain(target.iter().map(|t| t.id.clone()))
            .collect();
        let detail = Detail {
            snapshot: snap,
            created,
            fold_id: None,
        };
        let event = record(conn, &from.thread_id, "move", ctx, &topic_ids, &detail)?;
        Ok(Outcome {
            event_id: Some(event),
            topics: live_topics(conn, &topic_ids.into_iter().collect::<Vec<_>>())?,
            fold_id: None,
            replay: false,
        })
    })
}

/// Keeps a topic from settling (and, later, from folding by itself).
pub fn keep_open(conn: &Connection, topic: &str, keep: bool, ctx: Ctx<'_>) -> Result<Outcome> {
    if let Some(done) = replay(conn, ctx.op)? {
        return Ok(done);
    }
    let t = store::resolve(conn, topic)?.ok_or(ActionError::UnknownTopic)?;
    if t.kept_open == keep {
        return Ok(Outcome {
            event_id: None,
            topics: vec![t],
            fold_id: None,
            replay: false,
        });
    }
    atomically(conn, || {
        let scope = Scope {
            topics: [t.id.clone()].into(),
            ..Scope::default()
        };
        let snap = snapshot::capture(conn, &scope)?;
        conn.execute(
            "UPDATE topics SET kept_open = ?2 WHERE id = ?1",
            params![t.id, keep],
        )?;
        let detail = Detail {
            snapshot: snap,
            created: vec![],
            fold_id: None,
        };
        let event = record(conn, &t.thread_id, "keep_open", ctx, &scope.topics, &detail)?;
        Ok(Outcome {
            event_id: Some(event),
            topics: live_topics(conn, std::slice::from_ref(&t.id))?,
            fold_id: None,
            replay: false,
        })
    })
}

/// Dissolves a topic. No message is deleted: they are loose in the main chat again.
pub fn remove(conn: &Connection, topic: &str, ctx: Ctx<'_>) -> Result<Outcome> {
    if let Some(done) = replay(conn, ctx.op)? {
        return Ok(done);
    }
    let t = store::resolve(conn, topic)?.ok_or(ActionError::UnknownTopic)?;
    atomically(conn, || {
        let scope = Scope {
            topics: [t.id.clone()].into(),
            whole: [t.id.clone()].into(),
            ..Scope::default()
        };
        let snap = snapshot::capture(conn, &scope)?;
        conn.execute("DELETE FROM topic_folds WHERE topic_id = ?1", params![t.id])?;
        conn.execute(
            "DELETE FROM topic_messages WHERE topic_id = ?1",
            params![t.id],
        )?;
        conn.execute(
            "UPDATE topics SET removed_at = ?2 WHERE id = ?1",
            params![t.id, now()],
        )?;
        let detail = Detail {
            snapshot: snap,
            created: vec![],
            fold_id: None,
        };
        let event = record(conn, &t.thread_id, "remove", ctx, &scope.topics, &detail)?;
        Ok(Outcome {
            event_id: Some(event),
            topics: vec![],
            fold_id: None,
            replay: false,
        })
    })
}

/// An open topic settles: its cards and markers go and its stretches read in the chat at their own
/// time under a `#tag` header. Nothing is moved or deleted, and Undo (or [`bring_back`]) reverses it.
/// Whether the topic is *allowed* to settle (a quiet week, nothing waiting) is `settle::due`'s call;
/// this only does it.
pub fn settle(conn: &Connection, topic: &str, ctx: Ctx<'_>) -> Result<Outcome> {
    if let Some(done) = replay(conn, ctx.op)? {
        return Ok(done);
    }
    let t = store::resolve(conn, topic)?.ok_or(ActionError::UnknownTopic)?;
    if t.state != TopicState::Open {
        return Err(ActionError::NotOpen);
    }
    atomically(conn, || {
        let scope = Scope {
            topics: [t.id.clone()].into(),
            ..Scope::default()
        };
        let snap = snapshot::capture(conn, &scope)?;
        conn.execute(
            "UPDATE topics SET state = 'settled', settled_at = ?2 WHERE id = ?1",
            params![t.id, now()],
        )?;
        let detail = Detail {
            snapshot: snap,
            created: vec![],
            fold_id: None,
        };
        let event = record(conn, &t.thread_id, "settle", ctx, &scope.topics, &detail)?;
        Ok(Outcome {
            event_id: Some(event),
            topics: live_topics(conn, std::slice::from_ref(&t.id))?,
            fold_id: None,
            replay: false,
        })
    })
}

/// Every live fold of the topic is taken apart: its messages show in the chat again and nothing
/// else changes. Undo folds them again. Refused when nothing is folded.
pub fn unfold(conn: &Connection, topic: &str, ctx: Ctx<'_>) -> Result<Outcome> {
    if let Some(done) = replay(conn, ctx.op)? {
        return Ok(done);
    }
    let t = store::resolve(conn, topic)?.ok_or(ActionError::UnknownTopic)?;
    let folded: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM topic_folds WHERE topic_id = ?1 AND undone_at IS NULL)",
        params![t.id],
        |r| r.get(0),
    )?;
    if !folded {
        return Err(ActionError::NotFolded);
    }
    atomically(conn, || {
        let scope = Scope {
            topics: [t.id.clone()].into(),
            whole: [t.id.clone()].into(),
            ..Scope::default()
        };
        let snap = snapshot::capture(conn, &scope)?;
        conn.execute(
            "UPDATE topic_folds SET undone_at = ?2 WHERE topic_id = ?1 AND undone_at IS NULL",
            params![t.id, now()],
        )?;
        let detail = Detail {
            snapshot: snap,
            created: vec![],
            fold_id: None,
        };
        let event = record(conn, &t.thread_id, "unfold", ctx, &scope.topics, &detail)?;
        Ok(Outcome {
            event_id: Some(event),
            topics: live_topics(conn, std::slice::from_ref(&t.id))?,
            fold_id: None,
            replay: false,
        })
    })
}

/// A settled topic returns as open: the owner's tap, or HQ when asked.
pub fn bring_back(conn: &Connection, topic: &str, ctx: Ctx<'_>) -> Result<Outcome> {
    if let Some(done) = replay(conn, ctx.op)? {
        return Ok(done);
    }
    let t = store::resolve(conn, topic)?.ok_or(ActionError::UnknownTopic)?;
    if t.state != TopicState::Settled {
        return Err(ActionError::NotSettled);
    }
    atomically(conn, || {
        let scope = Scope {
            topics: [t.id.clone()].into(),
            ..Scope::default()
        };
        let snap = snapshot::capture(conn, &scope)?;
        conn.execute(
            "UPDATE topics SET state = 'open', settled_at = NULL, last_activity_at = ?2 WHERE id = ?1",
            params![t.id, now()],
        )?;
        let detail = Detail {
            snapshot: snap,
            created: vec![],
            fold_id: None,
        };
        let event = record(
            conn,
            &t.thread_id,
            "bring_back",
            ctx,
            &scope.topics,
            &detail,
        )?;
        Ok(Outcome {
            event_id: Some(event),
            topics: live_topics(conn, std::slice::from_ref(&t.id))?,
            fold_id: None,
            replay: false,
        })
    })
}

/// Undoes one event, if no later event touched the same topics.
/// Whether a later live action touched any of these topics, so Undo of `event_id` would be refused.
fn changed_since(
    conn: &Connection,
    event_id: i64,
    touched: &BTreeSet<String>,
) -> rusqlite::Result<bool> {
    let mut stmt = conn.prepare(
        "SELECT topic_ids FROM topic_events WHERE id > ?1 AND undone_at IS NULL AND action <> 'undo'",
    )?;
    let rows = stmt.query_map(params![event_id], |r| r.get::<_, String>(0))?;
    for other in rows {
        let ids: Vec<String> = serde_json::from_str(&other?).unwrap_or_default();
        if ids.iter().any(|i| touched.contains(i)) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The newest fold event of a topic that Undo can still take back, for the card the client draws.
pub fn fold_undo_event(conn: &Connection, topic_id: &str) -> anyhow::Result<Option<i64>> {
    let events: Vec<(i64, String)> = conn
        .prepare(
            "SELECT id, topic_ids FROM topic_events
              WHERE action = 'fold' AND undone_at IS NULL AND topic_ids LIKE ?1
              ORDER BY id DESC LIMIT 1",
        )?
        .query_map(params![format!("%\"{topic_id}\"%")], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let Some((id, topic_ids)) = events.into_iter().next() else {
        return Ok(None);
    };
    let touched: BTreeSet<String> = serde_json::from_str::<Vec<String>>(&topic_ids)
        .unwrap_or_default()
        .into_iter()
        .collect();
    Ok((!changed_since(conn, id, &touched)?).then_some(id))
}

/// Whether [`undo`] of `event_id` would go through now: it is a real action, not yet undone, and
/// no later action touched the same topics. The same checks `undo` makes, without changing anything.
pub fn can_undo(conn: &Connection, event_id: i64) -> anyhow::Result<bool> {
    let found: Option<(String, Option<String>)> = conn
        .query_row(
            "SELECT topic_ids, undone_at FROM topic_events WHERE id = ?1 AND action <> 'undo'",
            params![event_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((topic_ids, undone)) = found else {
        return Ok(false);
    };
    if undone.is_some() {
        return Ok(false);
    }
    let touched: BTreeSet<String> = serde_json::from_str::<Vec<String>>(&topic_ids)
        .unwrap_or_default()
        .into_iter()
        .collect();
    Ok(!changed_since(conn, event_id, &touched)?)
}

pub fn undo(conn: &Connection, event_id: i64, ctx: Ctx<'_>) -> Result<Outcome> {
    if let Some(done) = replay(conn, ctx.op)? {
        return Ok(done);
    }
    let found: Option<(String, String, String, Option<String>)> = conn
        .query_row(
            "SELECT thread_id, topic_ids, detail, undone_at FROM topic_events WHERE id = ?1 AND action <> 'undo'",
            params![event_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((thread_id, topic_ids, detail, undone)) = found else {
        return Err(ActionError::UnknownEvent);
    };
    if undone.is_some() {
        return Err(ActionError::AlreadyUndone);
    }
    let touched: BTreeSet<String> = serde_json::from_str::<Vec<String>>(&topic_ids)
        .unwrap_or_default()
        .into_iter()
        .collect();
    if changed_since(conn, event_id, &touched)? {
        return Err(ActionError::Changed);
    }
    let detail: Detail = serde_json::from_str(&detail)?;
    atomically(conn, || {
        snapshot::restore(conn, &detail.snapshot)?;
        for id in &detail.created {
            conn.execute("DELETE FROM topics WHERE id = ?1", params![id])?;
        }
        conn.execute(
            "UPDATE topic_events SET undone_at = ?2 WHERE id = ?1",
            params![event_id, now()],
        )?;
        let record_detail = Detail {
            snapshot: Snapshot::default(),
            created: vec![],
            fold_id: None,
        };
        let event = record(conn, &thread_id, "undo", ctx, &touched, &record_detail)?;
        Ok(Outcome {
            event_id: Some(event),
            topics: live_topics(conn, &touched.into_iter().collect::<Vec<_>>())?,
            fold_id: None,
            replay: false,
        })
    })
}
