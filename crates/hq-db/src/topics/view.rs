//! The list a client draws: messages, with each fold shown as one card or marker, paged by visible
//! items (`docs/TOPICS_CONTRACT.md`, section 3).
//!
//! A fold hides exactly its member messages. Its card (the topic's latest fold) or marker (an earlier
//! one) stands where its newest member stood, so the rule "show a fold's item at its last member and
//! skip its other members" gives the same list whichever way a client pages. A cursor is the place of
//! the last item sent in that direction, as the message's time and row, so it stays valid when
//! messages change around it.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::Result;
use rusqlite::{Connection, params};

use super::actions;
use super::store::{self, TopicRow};
use super::wire::{CONTRACT_VERSION, Item, MessagesView, TopicRef, ViewKind};
use crate::chat::{STORED_COLUMNS, StoredMessage, stored_row};

/// The most items a page may hold.
pub const MAX_ITEMS: usize = 200;
/// The page size when a client sends none.
pub const DEFAULT_ITEMS: usize = 40;

/// Where in the chat: a message's time and row, which is the order the chat is read in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pos {
    created_at: String,
    rowid: i64,
}

impl Pos {
    pub fn encode(&self) -> String {
        format!("c1:{}:{}", self.rowid, self.created_at)
    }

    pub fn decode(raw: &str) -> Option<Self> {
        let rest = raw.strip_prefix("c1:")?;
        let (rowid, created_at) = rest.split_once(':')?;
        Some(Self {
            created_at: created_at.to_string(),
            rowid: rowid.parse().ok()?,
        })
    }
}

/// Which page.
#[derive(Debug, Clone)]
pub enum Dir {
    /// The newest items.
    Newest,
    /// Older than a cursor.
    Before(Pos),
    /// Newer than a cursor.
    After(Pos),
    /// The page holding the item that shows this message.
    Around(String),
}

/// What the list is of.
#[derive(Debug, Clone)]
pub enum Mode {
    /// Every message as a message: topics off, or not the main chat.
    Flat,
    /// The main chat with folds drawn as cards and markers.
    Topics,
    /// One topic's own messages, folded or not.
    Topic(String),
}

#[derive(Debug, Clone)]
struct FoldInfo {
    id: String,
    topic_id: String,
    folded_at: String,
    count: i64,
    first_message_id: String,
    /// When the stretch's first message was written.
    first_at: String,
    last_message_id: String,
    last: Pos,
}

/// Live folds of the chat, by id.
fn folds(conn: &Connection, thread_id: &str) -> Result<BTreeMap<String, FoldInfo>> {
    let mut stmt = conn.prepare(
        "WITH mem AS (
            SELECT fm.fold_id, m.message_id, m.created_at, m.rowid AS rid, f.topic_id, f.folded_at,
                   ROW_NUMBER() OVER (PARTITION BY fm.fold_id ORDER BY m.created_at DESC, m.rowid DESC) AS rn_last,
                   ROW_NUMBER() OVER (PARTITION BY fm.fold_id ORDER BY m.created_at ASC, m.rowid ASC) AS rn_first,
                   COUNT(*) OVER (PARTITION BY fm.fold_id) AS cnt
              FROM topic_fold_messages fm
              JOIN topic_folds f ON f.id = fm.fold_id AND f.undone_at IS NULL AND f.thread_id = ?1
              JOIN topics tt ON tt.id = f.topic_id AND tt.state = 'open'
              JOIN chat_messages m ON m.message_id = fm.message_id)
         SELECT fold_id, message_id, created_at, rid, topic_id, folded_at, cnt, rn_last, rn_first
           FROM mem WHERE rn_last = 1 OR rn_first = 1",
    )?;
    let mut out: BTreeMap<String, FoldInfo> = BTreeMap::new();
    let rows = stmt.query_map(params![thread_id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, i64>(6)?,
            r.get::<_, i64>(7)?,
            r.get::<_, i64>(8)?,
        ))
    })?;
    for row in rows {
        let (fold, message, created_at, rowid, topic_id, folded_at, count, rn_last, rn_first) =
            row?;
        let e = out.entry(fold.clone()).or_insert_with(|| FoldInfo {
            id: fold,
            topic_id,
            folded_at,
            count,
            first_message_id: String::new(),
            first_at: String::new(),
            last_message_id: String::new(),
            last: Pos {
                created_at: String::new(),
                rowid: 0,
            },
        });
        if rn_first == 1 {
            e.first_message_id = message.clone();
            e.first_at = created_at.clone();
        }
        if rn_last == 1 {
            e.last_message_id = message;
            e.last = Pos { created_at, rowid };
        }
    }
    Ok(out)
}

/// The fold that is each topic's card: its newest.
fn cards(folds: &BTreeMap<String, FoldInfo>) -> BTreeMap<String, String> {
    let mut best: BTreeMap<String, &FoldInfo> = BTreeMap::new();
    for f in folds.values() {
        let better = best.get(&f.topic_id).is_none_or(|b| {
            (&f.last.created_at, f.last.rowid) > (&b.last.created_at, b.last.rowid)
        });
        if better {
            best.insert(f.topic_id.clone(), f);
        }
    }
    best.into_iter().map(|(t, f)| (t, f.id.clone())).collect()
}

/// A scanned message with its place, its topic id, the fold hiding it, and whether it starts a
/// stretch of a settled topic (so a `#tag` header goes above it).
type Row = (StoredMessage, Pos, Option<String>, Option<String>, bool);

struct Scan<'a> {
    conn: &'a Connection,
    thread_id: &'a str,
    mode: &'a Mode,
    folds: BTreeMap<String, FoldInfo>,
    cards: BTreeMap<String, String>,
    topics: BTreeMap<String, Option<TopicRow>>,
}

/// The chat a list is of, or any topic chat.
const TOPIC_CHATS: &str = "m.thread_id IN (SELECT ?1 UNION ALL SELECT thread_id FROM chat_threads WHERE thread_type = 'topic')";

fn qualified_columns() -> String {
    STORED_COLUMNS
        .split(", ")
        .map(|c| format!("m.{c}"))
        .collect::<Vec<_>>()
        .join(", ")
}

impl Scan<'_> {
    fn topic(&mut self, id: &str) -> Result<Option<TopicRow>> {
        if !self.topics.contains_key(id) {
            let t = store::get(self.conn, id)?;
            self.topics.insert(id.to_string(), t);
        }
        Ok(self.topics[id].clone())
    }

    fn topic_ref(&mut self, id: &str) -> Result<Option<TopicRef>> {
        Ok(self.topic(id)?.map(|t| t.as_ref()))
    }

    /// A chunk of messages beyond `from` in the direction, nearest first.
    fn chunk(
        &self,
        from: Option<&Pos>,
        inclusive: bool,
        backwards: bool,
        size: i64,
    ) -> Result<Vec<Row>> {
        let cmp = match (backwards, inclusive) {
            (true, true) => "<=",
            (true, false) => "<",
            (false, true) => ">=",
            (false, false) => ">",
        };
        let order = if backwards { "DESC" } else { "ASC" };
        let only_topic = match self.mode {
            Mode::Topic(_) => {
                "AND EXISTS (SELECT 1 FROM topic_messages t WHERE t.message_id = m.message_id AND t.topic_id = ?5)"
            }
            _ => "AND (?5 IS NULL OR 1)",
        };
        let topic_id = match self.mode {
            Mode::Topic(id) => Some(id.clone()),
            _ => None,
        };
        // A topic's page shows what was filed from the main chat and what its own chats hold.
        let chats = match self.mode {
            Mode::Topic(_) => TOPIC_CHATS,
            _ => "m.thread_id = ?1",
        };
        let sql = format!(
            "SELECT {cols}, m.rowid,
                    (SELECT tm.topic_id FROM topic_messages tm WHERE tm.message_id = m.message_id),
                    (SELECT fm.fold_id FROM topic_fold_messages fm JOIN topic_folds f ON f.id = fm.fold_id
                      WHERE fm.message_id = m.message_id AND f.undone_at IS NULL LIMIT 1),
                    (?6 = 1 AND EXISTS (
                        SELECT 1 FROM topic_messages tm JOIN topics t ON t.id = tm.topic_id AND t.state = 'settled'
                         WHERE tm.message_id = m.message_id
                           AND COALESCE((SELECT tp.topic_id FROM chat_messages p
                                           LEFT JOIN topic_messages tp ON tp.message_id = p.message_id
                                          WHERE p.thread_id = m.thread_id AND (p.created_at, p.rowid) < (m.created_at, m.rowid)
                                          ORDER BY p.created_at DESC, p.rowid DESC LIMIT 1), '') <> t.id))
               FROM chat_messages m
              WHERE {chats} AND (?2 IS NULL OR (m.created_at, m.rowid) {cmp} (?2, ?3)) {only_topic}
              ORDER BY m.created_at {order}, m.rowid {order} LIMIT ?4",
            cols = qualified_columns(),
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(
            params![
                self.thread_id,
                from.map(|p| p.created_at.as_str()),
                from.map(|p| p.rowid),
                size,
                topic_id,
                i64::from(matches!(self.mode, Mode::Topics))
            ],
            |r| {
                let msg = stored_row(r)?;
                let rowid: i64 = r.get(10)?;
                let pos = Pos {
                    created_at: msg.message.created_at.clone(),
                    rowid,
                };
                Ok((msg, pos, r.get(11)?, r.get(12)?, r.get::<_, i64>(13)? != 0))
            },
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Up to `want` items beyond `from`, in reading order of the scan (nearest first).
    fn items(
        &mut self,
        from: Option<&Pos>,
        inclusive: bool,
        backwards: bool,
        want: usize,
    ) -> Result<Vec<(Pos, Item)>> {
        let mut out: Vec<(Pos, Item)> = Vec::new();
        let mut cursor = from.cloned();
        let mut first = true;
        let mut seen: BTreeSet<String> = BTreeSet::new();
        loop {
            let size = (want.max(20) * 3) as i64;
            let rows = self.chunk(cursor.as_ref(), inclusive && first, backwards, size)?;
            first = false;
            let full = rows.len() as i64 == size;
            let Some(last) = rows.last().map(|r| r.1.clone()) else {
                break;
            };
            for (msg, pos, topic_id, fold_id, starts_stretch) in rows {
                if !seen.insert(msg.message.message_id.clone()) {
                    continue;
                }
                let mut made = self.item(msg, topic_id, fold_id, starts_stretch)?;
                // Nearest first when scanning back, so the header ends up above its message once
                // the page is turned around. The two are never split across a page.
                if backwards {
                    made.reverse();
                }
                let any = !made.is_empty();
                for item in made {
                    out.push((pos.clone(), item));
                }
                if any && out.len() >= want {
                    return Ok(out);
                }
            }
            if !full {
                break;
            }
            cursor = Some(last);
        }
        Ok(out)
    }

    /// The items a message becomes, in reading order: nothing when it is hidden behind a fold shown
    /// elsewhere, a `#tag` header and then the message when it opens a stretch of a settled topic,
    /// else one item.
    fn item(
        &mut self,
        msg: StoredMessage,
        topic_id: Option<String>,
        fold_id: Option<String>,
        starts_stretch: bool,
    ) -> Result<Vec<Item>> {
        let header = if starts_stretch && let Some(id) = topic_id.as_deref() {
            match self.topic(id)? {
                Some(t) => Some(Item::TagHeader {
                    item_id: format!("tag:{}", msg.message.message_id),
                    topic: t.as_ref(),
                    at: msg.message.created_at.clone(),
                    message_count: store::message_count(self.conn, &t.id)?,
                    settled_at: t.settled_at.clone(),
                }),
                None => None,
            }
        } else {
            None
        };
        let main = self.main_item(msg, topic_id, fold_id)?;
        Ok(header.into_iter().chain(main).collect())
    }

    fn main_item(
        &mut self,
        msg: StoredMessage,
        topic_id: Option<String>,
        fold_id: Option<String>,
    ) -> Result<Option<Item>> {
        if matches!(self.mode, Mode::Topics)
            && let Some(fold) = fold_id.as_deref().and_then(|f| self.folds.get(f)).cloned()
        {
            if fold.last_message_id != msg.message.message_id {
                return Ok(None);
            }
            let Some(topic) = self.topic_ref(&fold.topic_id)? else {
                return Ok(None);
            };
            let is_card = self.cards.get(&fold.topic_id) == Some(&fold.id);
            if !is_card {
                return Ok(Some(Item::Marker {
                    item_id: format!("marker:{}", fold.id),
                    topic,
                    fold_id: fold.id.clone(),
                    count: fold.count,
                    first_message_id: fold.first_message_id,
                    last_message_id: fold.last_message_id,
                    first_at: fold.first_at,
                    at: fold.last.created_at,
                }));
            }
            let row = self.topic(&fold.topic_id)?;
            let (needs_owner, running, last_activity_at) = match &row {
                Some(t) => (
                    store::needs_owner(self.conn, t)?,
                    store::running(self.conn, t)?,
                    t.last_activity_at.clone(),
                ),
                None => (false, false, fold.folded_at.clone()),
            };
            let stretches = self
                .folds
                .values()
                .filter(|f| f.topic_id == fold.topic_id && f.id != fold.id)
                .count() as i64;
            return Ok(Some(Item::Card {
                item_id: format!("card:{}", fold.id),
                topic,
                fold_id: fold.id.clone(),
                count: fold.count,
                first_message_id: fold.first_message_id,
                last_message_id: fold.last_message_id,
                first_at: fold.first_at,
                undo_event: actions::fold_undo_event(self.conn, &fold.topic_id)?,
                stretches,
                line: super::summary::valid(self.conn, &fold.topic_id)?.map(|s| s.line),
                needs_owner,
                running,
                folded_at: fold.folded_at,
                last_activity_at,
            }));
        }
        let topic = match (&self.mode, topic_id) {
            (Mode::Flat, _) => None,
            (_, Some(id)) => self.topic_ref(&id)?,
            _ => None,
        };
        Ok(Some(Item::Message {
            item_id: format!("m:{}", msg.message.message_id),
            message: Box::new(msg),
            topic,
        }))
    }

    /// Makes a page hold every run of quiet cards whole, so a group is the same group whichever page
    /// shows it: while the page's first or last item is a quiet card and the next one beyond it is
    /// too, that one is taken in as well. A page may then be a few items over its limit.
    fn whole_runs(&mut self, items: &mut Vec<(Pos, Item)>) -> Result<()> {
        for _ in 0..MAX_RUN {
            let Some((pos, item)) = items.last() else {
                break;
            };
            if !is_quiet_card(item) {
                break;
            }
            let next = self.items(Some(&pos.clone()), false, false, 1)?;
            match next.into_iter().next() {
                Some((p, it)) if is_quiet_card(&it) => items.push((p, it)),
                _ => break,
            }
        }
        for _ in 0..MAX_RUN {
            let Some((pos, item)) = items.first() else {
                break;
            };
            if !is_quiet_card(item) {
                break;
            }
            let prev = self.items(Some(&pos.clone()), false, true, 1)?;
            match prev.into_iter().next() {
                Some((p, it)) if is_quiet_card(&it) => items.insert(0, (p, it)),
                _ => break,
            }
        }
        Ok(())
    }

    fn any_beyond(&self, from: &Pos, backwards: bool) -> Result<bool> {
        Ok(!self.chunk(Some(from), false, backwards, 1)?.is_empty())
    }
}

/// The longest run of quiet cards a page pulls in whole.
const MAX_RUN: usize = 50;

/// A card with nothing waiting on the owner and nothing running: the only kind that may be grouped.
fn is_quiet_card(item: &Item) -> bool {
    matches!(
        item,
        Item::Card {
            needs_owner: false,
            running: false,
            ..
        }
    )
}

/// Two or more neighbouring quiet cards become one "N topics" row. A card that needs the owner or
/// has a helper running is never inside one. Cursors are taken before this, from the first and last
/// card of the run, so paging is unaffected.
fn group_quiet_cards(items: Vec<(Pos, Item)>) -> Vec<(Pos, Item)> {
    let mut out: Vec<(Pos, Item)> = Vec::with_capacity(items.len());
    let mut run: Vec<(Pos, Item)> = Vec::new();
    fn flush(run: &mut Vec<(Pos, Item)>, out: &mut Vec<(Pos, Item)>) {
        match run.len() {
            0 => {}
            1 => out.append(run),
            _ => {
                let cards = std::mem::take(run);
                let last_pos = cards
                    .last()
                    .map(|(p, _)| p.clone())
                    .expect("a run has cards");
                let mut topics = Vec::new();
                let mut fold_ids = Vec::new();
                let mut first_at: Option<String> = None;
                for (_, card) in cards.iter().rev() {
                    if let Item::Card {
                        topic,
                        fold_id,
                        first_at: f,
                        ..
                    } = card
                    {
                        if topics.len() < 3 {
                            topics.push(topic.clone());
                        }
                        fold_ids.push(fold_id.clone());
                        if first_at.as_ref().is_none_or(|cur| f < cur) {
                            first_at = Some(f.clone());
                        }
                    }
                }
                let oldest = fold_ids.last().cloned().unwrap_or_default();
                out.push((
                    last_pos.clone(),
                    Item::Group {
                        item_id: format!("group:{oldest}"),
                        count: fold_ids.len() as i64,
                        topics,
                        fold_ids,
                        first_at: first_at.unwrap_or_default(),
                        last_at: last_pos.created_at,
                    },
                ));
            }
        }
    }
    for entry in items {
        if is_quiet_card(&entry.1) {
            run.push(entry);
        } else {
            flush(&mut run, &mut out);
            out.push(entry);
        }
    }
    flush(&mut run, &mut out);
    out
}

/// Whether the chat has a settled topic with messages: its stretches carry `#tag` headers.
fn has_settled(conn: &Connection, thread_id: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM topics t WHERE t.thread_id = ?1 AND t.state = 'settled'
                          AND t.merged_into IS NULL AND t.removed_at IS NULL
                          AND EXISTS (SELECT 1 FROM topic_messages tm WHERE tm.topic_id = t.id))",
        params![thread_id],
        |r| r.get(0),
    )?)
}

/// One page of the list.
pub fn page(
    conn: &Connection,
    thread_id: &str,
    mode: &Mode,
    dir: &Dir,
    limit: usize,
) -> Result<MessagesView> {
    let limit = limit.clamp(1, MAX_ITEMS);
    let (folds, cards) = match mode {
        Mode::Topics => {
            let f = folds(conn, thread_id)?;
            let c = cards(&f);
            (f, c)
        }
        _ => (BTreeMap::new(), BTreeMap::new()),
    };
    let mut scan = Scan {
        conn,
        thread_id,
        mode,
        folds,
        cards,
        topics: BTreeMap::new(),
    };
    let mut items: Vec<(Pos, Item)> = match dir {
        Dir::Newest => {
            let mut v = scan.items(None, true, true, limit)?;
            v.reverse();
            v
        }
        Dir::Before(p) => {
            let mut v = scan.items(Some(p), false, true, limit)?;
            v.reverse();
            v
        }
        Dir::After(p) => scan.items(Some(p), false, false, limit)?,
        Dir::Around(message_id) => {
            let anchor = anchor_of(
                conn,
                thread_id,
                message_id,
                &scan.folds,
                matches!(mode, Mode::Topics),
                matches!(mode, Mode::Topic(_)),
            )?;
            match anchor {
                None => Vec::new(),
                Some(p) => {
                    let mut back = scan.items(Some(&p), true, true, limit / 2 + 1)?;
                    back.reverse();
                    let fwd = scan.items(Some(&p), false, false, limit / 2)?;
                    back.extend(fwd);
                    back
                }
            }
        }
    };
    items.truncate(MAX_ITEMS * 2);
    if matches!(mode, Mode::Topics) {
        scan.whole_runs(&mut items)?;
    }
    let older = match items.first() {
        Some((p, _)) if scan.any_beyond(p, true)? => Some(p.encode()),
        _ => None,
    };
    let newer = match items.last() {
        Some((p, _)) if scan.any_beyond(p, false)? => Some(p.encode()),
        _ => None,
    };
    // Folds, or a settled topic whose stretches carry a header, make the list a topics list.
    let any_fold = !scan.folds.is_empty() || has_settled(conn, thread_id)?;
    let items = if matches!(mode, Mode::Topics) {
        group_quiet_cards(items)
    } else {
        items
    };
    Ok(MessagesView {
        contract: CONTRACT_VERSION,
        view: if matches!(mode, Mode::Flat) || (matches!(mode, Mode::Topics) && !any_fold) {
            ViewKind::Flat
        } else {
            ViewKind::Topics
        },
        rev: store::rev(conn)?,
        items: items.into_iter().map(|(_, i)| i).collect(),
        older,
        newer,
    })
}

/// Where the item showing `message_id` stands: the message, or the last member of its fold.
fn anchor_of(
    conn: &Connection,
    thread_id: &str,
    message_id: &str,
    folds: &BTreeMap<String, FoldInfo>,
    topics: bool,
    topic_page: bool,
) -> Result<Option<Pos>> {
    use rusqlite::OptionalExtension;
    let chats = if topic_page {
        TOPIC_CHATS
    } else {
        "m.thread_id = ?1"
    };
    let row: Option<(String, i64, Option<String>)> = conn
        .query_row(
            &format!(
                "SELECT m.created_at, m.rowid,
                    (SELECT fm.fold_id FROM topic_fold_messages fm JOIN topic_folds f ON f.id = fm.fold_id
                      WHERE fm.message_id = m.message_id AND f.undone_at IS NULL LIMIT 1)
               FROM chat_messages m WHERE {chats} AND m.message_id = ?2"
            ),
            params![thread_id, message_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    Ok(row.map(|(created_at, rowid, fold)| {
        match fold
            .as_deref()
            .and_then(|f| folds.get(f))
            .filter(|_| topics)
        {
            Some(f) => f.last.clone(),
            None => Pos { created_at, rowid },
        }
    }))
}

/// What a deep link to a message should open (`GET /api/topics/locate`). `None` when there is no
/// such message.
pub fn locate(conn: &Connection, message_id: &str) -> Result<Option<super::wire::Placement>> {
    use rusqlite::OptionalExtension;
    let thread_id: Option<String> = conn
        .query_row(
            "SELECT thread_id FROM chat_messages WHERE message_id = ?1",
            params![message_id],
            |r| r.get(0),
        )
        .optional()?;
    let Some(thread_id) = thread_id else {
        return Ok(None);
    };
    let topic = store::topic_of_message(conn, message_id)?;
    let fold_id: Option<String> = conn
        .query_row(
            "SELECT fm.fold_id FROM topic_fold_messages fm JOIN topic_folds f ON f.id = fm.fold_id
              WHERE fm.message_id = ?1 AND f.undone_at IS NULL LIMIT 1",
            params![message_id],
            |r| r.get(0),
        )
        .optional()?;
    let settled = match &topic {
        Some(t) => {
            store::get(conn, &t.id)?.is_some_and(|t| t.state == super::wire::TopicState::Settled)
        }
        None => false,
    };
    let item_id = match (&fold_id, &topic) {
        (Some(fold), Some(t)) => {
            let live = folds(conn, &thread_id)?;
            if cards(&live).get(&t.id) == Some(fold) {
                format!("card:{fold}")
            } else {
                format!("marker:{fold}")
            }
        }
        _ => format!("m:{message_id}"),
    };
    Ok(Some(super::wire::Placement {
        thread_id,
        item_id,
        topic,
        fold_id,
        settled,
    }))
}
