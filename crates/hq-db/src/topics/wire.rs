//! The JSON the topics routes send and accept, version [`CONTRACT_VERSION`].
//!
//! The web and Android apps build against `docs/TOPICS_CONTRACT.md`; these types are the same
//! shapes in Rust, and the tests at the bottom pin each one's JSON so the doc and the server cannot
//! drift apart quietly. A change that breaks an existing field raises [`CONTRACT_VERSION`]; adding
//! an optional field does not. Clients must ignore fields and item kinds they do not know.

use serde::{Deserialize, Serialize};

use crate::chat::StoredMessage;

/// The version `GET /api/topics/config` reports as `contract`.
pub const CONTRACT_VERSION: u32 = 2;

/// `meta.work` on a chat message: which piece of work wrote it. Absent on messages that are not
/// about work (a plain exchange with the owner).
pub const WORK_META_KEY: &str = "work";

/// What kind of line a work-stamped message is. Clients group by the ids, and use the kind to pick
/// the wording of a row. A kind a client does not know reads as [`WorkKind::Other`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkKind {
    /// A session driver's update or check-in (`Sent to ...`, `Left ... working`, `finished a turn`).
    DriverUpdate,
    /// The assistant's reply to a turn the driver started.
    DriverReply,
    /// HQ started driving a session (shown once per session).
    DriveOn,
    /// A task finished.
    TaskDone,
    /// A coder job ended.
    CoderResult,
    /// An offer, shelf line, reminder, watch or approval follow-up that belongs to a piece of work.
    Side,
    #[serde(other)]
    Other,
}

/// The shape of `meta.work`. At least one id is set on any message that carries it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkStamp {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initiative_id: Option<String>,
    /// The routine whose run wrote the message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routine_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<WorkKind>,
}

impl WorkStamp {
    /// Whether the stamp names nothing, so it should not be written.
    pub fn is_empty(&self) -> bool {
        self.session_id.is_none()
            && self.task_id.is_none()
            && self.initiative_id.is_none()
            && self.routine_id.is_none()
    }

    /// The id clients group consecutive rows by: the session when there is one, else the task.
    pub fn group_key(&self) -> Option<&str> {
        self.session_id.as_deref().or(self.task_id.as_deref())
    }
}

/// `GET /api/topics/config`. A server without this route is an old server: hide topic UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopicsConfig {
    pub contract: u32,
    /// Topics are on. Off, `view=topics` answers the flat chat and every action answers 409.
    pub enabled: bool,
    /// Nothing from the owner for this long folds quiet topics (R4; shown for the settings page).
    pub fold_after_minutes: u32,
    /// A topic quiet this long settles (R5).
    pub settle_after_days: u32,
}

/// A topic named inside another object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopicRef {
    pub id: String,
    /// `#tag` without the hash; unique, and kept as an alias after a rename or merge.
    pub tag: String,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TopicState {
    Open,
    Settled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Topic {
    #[serde(flatten)]
    pub topic: TopicRef,
    pub state: TopicState,
    pub kept_open: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initiative_id: Option<String>,
    pub created_at: String,
    pub last_activity_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settled_at: Option<String>,
    pub message_count: i64,
    /// The latest stretch is folded into a card.
    pub folded: bool,
    /// Something in it waits on the owner. Such a card is never collapsed into a group.
    pub needs_owner: bool,
    /// What is still open: the task to name first and how many there are. Absent when none is
    /// blocked or waiting for review.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_work: Option<OpenWork>,
    /// A helper or task of this topic is running.
    pub running: bool,
    /// One line of where it stands, as on its card. Absent until a summary exists and while it is
    /// out of date.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<String>,
}

/// One entry of the mixed list `view=topics` returns, oldest first. `item_id` is stable across
/// refetches and is the key a client renders by.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Item {
    /// A message, exactly as the flat chat sends it (`meta.work` and all).
    Message {
        item_id: String,
        message: Box<StoredMessage>,
        /// The topic the message belongs to, when it has one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        topic: Option<TopicRef>,
    },
    /// A folded topic's latest stretch, at the time of that stretch's last message.
    Card {
        item_id: String,
        topic: TopicRef,
        fold_id: String,
        /// Messages the card stands for.
        count: i64,
        first_message_id: String,
        last_message_id: String,
        /// When the stretch's first message was written.
        first_at: String,
        /// The event that made this fold, while Undo would still work: pass it to
        /// `POST /api/topics/events/{id}/undo` to unfold. Absent once a later action touched the
        /// topic, so a client offers Undo only when it is there.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        undo_event: Option<i64>,
        /// Earlier stretches of the topic, shown as markers.
        stretches: i64,
        /// One line of where it stands, once the topic has a summary (R4).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        line: Option<String>,
        needs_owner: bool,
        running: bool,
        folded_at: String,
        last_activity_at: String,
    },
    /// An earlier folded stretch of a topic, one line at its own time.
    Marker {
        item_id: String,
        topic: TopicRef,
        fold_id: String,
        count: i64,
        first_message_id: String,
        last_message_id: String,
        /// When the stretch's first message was written; `at` is its last.
        first_at: String,
        at: String,
    },
    /// Above each stretch of a settled topic, so its messages read under their `#tag`.
    TagHeader {
        item_id: String,
        topic: TopicRef,
        at: String,
        /// Messages in the topic ("52 messages").
        message_count: i64,
        /// When the topic settled ("settled 19 November"); absent while it is open.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        settled_at: Option<String>,
    },
    /// Neighbouring quiet cards collapsed into one "N topics" row (R5).
    Group {
        item_id: String,
        count: i64,
        /// Up to three, newest first.
        topics: Vec<TopicRef>,
        fold_ids: Vec<String>,
        first_at: String,
        last_at: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewKind {
    /// Every item is a `message`: topics are off, the chat is not the main chat, or nothing is folded.
    Flat,
    Topics,
}

/// `GET /api/threads/{id}/messages?view=topics` (and `GET /api/topics/{id}/messages`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MessagesView {
    pub contract: u32,
    pub view: ViewKind,
    /// Moves on every topic change. A `topics:sync` frame carries the new value; a client holding
    /// a smaller one refetches.
    pub rev: i64,
    pub items: Vec<Item>,
    /// Pass as `before` for the next older page; `None` at the start of the chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub older: Option<String>,
    /// Pass as `after` for the next newer page; `None` at the newest item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub newer: Option<String>,
}

/// `GET /api/topics/locate?message_id=`: what to open for a deep link to one message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Placement {
    /// The chat the message is in.
    pub thread_id: String,
    /// The item that stands for the message in the mixed list (`view=topics`): `card:<fold_id>`,
    /// `marker:<fold_id>` when an earlier stretch hides it, else `m:<message_id>`. Open the chat
    /// with `view=topics&around=<message_id>` and scroll to this item.
    pub item_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<TopicRef>,
    /// The fold that currently hides the message (open that card), if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fold_id: Option<String>,
    pub settled: bool,
}

/// A topic in search results (`GET /api/threads/search`, `topics`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TopicHit {
    pub topic: TopicRef,
    pub state: TopicState,
    /// Messages in the topic.
    pub message_count: i64,
    /// Messages in the topic that matched the words typed; 0 when only its name matched.
    pub match_count: i64,
    pub last_activity_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settled_at: Option<String>,
}

/// What a topic's page links to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TopicDetail {
    pub topic: Topic,
    pub stretches: i64,
    pub tasks: Vec<LinkedTask>,
    pub sessions: Vec<LinkedSession>,
    /// Pull requests named in the topic's tasks and helper reports.
    pub pull_requests: Vec<String>,
    /// Related topics (R5). Empty before then.
    pub related: Vec<RelatedTopic>,
    /// Where it stands, once a model has written a summary (R4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// The first notes of the topic (Vault V3). Absent when the server did not look.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<TopicNotes>,
    /// Folders the owner bound to the topic (Vault V3).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<String>,
    /// The topic's own chat, when it has one (section 11). The server adds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat: Option<TopicChat>,
    /// The last things said about the topic elsewhere, oldest first, while its own chat is still
    /// empty: so opening it shows where the talk was left.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recent: Vec<Said>,
    /// What the owner may want to say next here. Absent when there is nothing to offer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starters: Option<Starters>,
}

/// One earlier message of a topic, cut short.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Said {
    pub message_id: String,
    /// `user` or `assistant`.
    pub role: String,
    pub text: String,
    pub created_at: String,
}

/// Ready messages for a topic's own chat. A tap sends exactly the words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Starters {
    pub items: Vec<String>,
    /// The newest message of the topic's chat when these were worked out, absent while it is empty.
    /// An app shows them only while that is still its newest message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

/// A topic's own chat: where to send, and whether anything is happening in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopicChat {
    pub thread_id: String,
    /// A reply is being written in it now.
    pub running: bool,
    /// An approval or a question raised in it waits for the owner.
    pub needs_owner: bool,
    /// HQ has written in it since the owner last had it in front of them, on any device.
    #[serde(default)]
    pub unread: bool,
    /// When HQ last wrote in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_reply_at: Option<String>,
}

/// One note of a topic: how it is in, and the file's own time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopicNote {
    pub path: String,
    pub title: String,
    pub mtime: String,
    /// `task`, `folder` or `owner`.
    pub source: String,
}

/// A page of a topic's notes (`docs/TOPICS_CONTRACT.md` section 10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopicNotes {
    pub items: Vec<TopicNote>,
    pub total: usize,
    /// The note index has not finished its first pass: ask again later.
    pub partial: bool,
}

impl From<super::notes::NotesPage> for TopicNotes {
    fn from(page: super::notes::NotesPage) -> Self {
        Self {
            total: page.total,
            partial: page.partial,
            items: page
                .items
                .into_iter()
                .map(|n| TopicNote {
                    mtime: chrono::DateTime::from_timestamp(n.mtime, 0)
                        .unwrap_or_default()
                        .to_rfc3339(),
                    source: match n.source {
                        super::notes::Source::Owner => "owner",
                        super::notes::Source::Task => "task",
                        super::notes::Source::Folder => "folder",
                    }
                    .to_string(),
                    path: n.path,
                    title: n.title,
                })
                .collect(),
        }
    }
}

/// `POST /api/topics/{id}/notes/add`, `notes/remove`, `folders/bind` and `folders/unbind`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathRequest {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_op_id: Option<String>,
}

/// `POST /api/topics`: an empty topic the owner names, to give a folder a subject.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateTopicRequest {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_op_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkedTask {
    pub id: String,
    pub display_id: String,
    pub title: String,
    pub status: String,
    /// The owner is who it waits on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub needs_owner: bool,
    /// What a blocked task waits for, when its worker said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_on: Option<String>,
}

/// The unfinished work of a topic, in one line: see [`Topic::open_work`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenWork {
    pub title: String,
    /// `blocked` or `ready_for_review`.
    pub status: String,
    pub count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkedSession {
    pub id: String,
    pub name: String,
    pub state: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RelatedTopic {
    pub topic: TopicRef,
    /// `referenced`, `shared_entity`, `similar` or `owner`.
    pub kind: String,
    pub score: f64,
}

/// Where a moved or folded message goes. `Loose` takes it out of every topic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    Topic { id: String },
    New { name: String },
    Loose,
}

/// `POST /api/topics/fold`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoldRequest {
    /// The messages to fold, in any order. Where they already belong to a topic they stay in it;
    /// loose ones join `into`.
    pub message_ids: Vec<String>,
    pub into: Target,
    /// Makes a retry of the same tap a no-op.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_op_id: Option<String>,
}

/// `POST /api/topics/{id}/rename`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenameRequest {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_op_id: Option<String>,
}

/// `POST /api/topics/{id}/merge`: this topic becomes `into`; its tag stays as an alias.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeRequest {
    pub into: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_op_id: Option<String>,
}

/// `POST /api/topics/{id}/move`: messages of this topic go to `to`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveRequest {
    pub message_ids: Vec<String>,
    pub to: Target,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_op_id: Option<String>,
}

/// `POST /api/topics/{id}/keep-open`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeepOpenRequest {
    pub kept_open: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_op_id: Option<String>,
}

/// The answer to every action. `undo_event` is what `POST /api/topics/events/{id}/undo` takes; it
/// is `None` for an action that has no undo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActionResult {
    pub ok: bool,
    pub rev: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo_event: Option<i64>,
    /// The topics the action changed, as they are now.
    pub topics: Vec<Topic>,
    /// The fold an action made, when it made one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fold_id: Option<String>,
}

/// The WebSocket frame sent to every device after a topic change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncFrame {
    /// Always [`SYNC_FRAME_TYPE`].
    #[serde(rename = "type")]
    pub kind: String,
    pub thread_id: String,
    pub rev: i64,
    pub topic_ids: Vec<String>,
}

pub const SYNC_FRAME_TYPE: &str = "topics:sync";

/// What an edit or regenerate answers when later messages belong to topics. The frame is the
/// usual `chat_rejected`, with this `reason`.
pub const EDIT_BLOCKED_REASON: &str = "edit_blocked_by_topics";

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tref() -> TopicRef {
        TopicRef {
            id: "t1".into(),
            tag: "website".into(),
            name: "Website".into(),
        }
    }

    #[test]
    fn work_stamp_omits_what_is_unset() {
        let stamp = WorkStamp {
            session_id: Some("s1".into()),
            kind: Some(WorkKind::DriverUpdate),
            ..WorkStamp::default()
        };
        assert_eq!(
            serde_json::to_value(&stamp).unwrap(),
            json!({"session_id": "s1", "kind": "driver_update"})
        );
        assert_eq!(stamp.group_key(), Some("s1"));
        assert!(!stamp.is_empty());
        assert!(WorkStamp::default().is_empty());
    }

    #[test]
    fn unknown_work_kind_reads_as_other() {
        let stamp: WorkStamp =
            serde_json::from_value(json!({"task_id": "k1", "kind": "from_the_future"})).unwrap();
        assert_eq!(stamp.kind, Some(WorkKind::Other));
        assert_eq!(stamp.group_key(), Some("k1"));
    }

    #[test]
    fn topic_flattens_its_ref() {
        let topic = Topic {
            topic: tref(),
            state: TopicState::Open,
            kept_open: false,
            initiative_id: None,
            created_at: "2026-12-04T10:00:00Z".into(),
            last_activity_at: "2026-12-04T11:00:00Z".into(),
            settled_at: None,
            message_count: 3,
            folded: true,
            needs_owner: false,
            open_work: None,
            running: false,
            line: None,
        };
        let v = serde_json::to_value(&topic).unwrap();
        assert!(v.get("line").is_none());
        assert_eq!(v["id"], "t1");
        assert_eq!(v["tag"], "website");
        assert_eq!(v["state"], "open");
        assert!(v.get("settled_at").is_none());
        assert_eq!(serde_json::from_value::<Topic>(v).unwrap(), topic);
    }

    #[test]
    fn items_are_tagged_by_kind() {
        let marker = Item::Marker {
            item_id: "marker:f1".into(),
            topic: tref(),
            fold_id: "f1".into(),
            count: 4,
            first_message_id: "m1".into(),
            last_message_id: "m4".into(),
            first_at: "2026-12-04T09:00:00Z".into(),
            at: "2026-12-04T10:00:00Z".into(),
        };
        let v = serde_json::to_value(&marker).unwrap();
        assert_eq!(v["kind"], "marker");
        assert_eq!(v["topic"]["tag"], "website");
        let back = serde_json::from_value::<Item>(v.clone()).unwrap();
        assert_eq!(serde_json::to_value(back).unwrap(), v);
        let _ = marker;

        let header = serde_json::to_value(Item::TagHeader {
            item_id: "tag:t1:1".into(),
            topic: tref(),
            at: "2026-12-04T10:00:00Z".into(),
            message_count: 52,
            settled_at: Some("2026-11-19T08:00:00Z".into()),
        })
        .unwrap();
        assert_eq!(header["kind"], "tag_header");
        assert_eq!(header["message_count"], 52);
        assert_eq!(header["settled_at"], "2026-11-19T08:00:00Z");

        let group = serde_json::to_value(Item::Group {
            item_id: "group:f1".into(),
            count: 5,
            topics: vec![tref()],
            fold_ids: vec!["f1".into()],
            first_at: "a".into(),
            last_at: "b".into(),
        })
        .unwrap();
        assert_eq!(group["kind"], "group");
    }

    #[test]
    fn message_item_nests_the_stored_message() {
        let item = Item::Message {
            item_id: "m:m1".into(),
            message: Box::new(StoredMessage {
                message: crate::chat::ChatMessage {
                    message_id: "m1".into(),
                    thread_id: "th".into(),
                    role: "assistant".into(),
                    content: "hi".into(),
                    created_at: "2026-12-04T10:00:00Z".into(),
                },
                meta: Some(json!({"work": {"session_id": "s1"}})),
                recorded_via: None,
                marks: Default::default(),
            }),
            topic: None,
        };
        let v = serde_json::to_value(&item).unwrap();
        assert_eq!(v["kind"], "message");
        assert_eq!(v["message"]["message_id"], "m1");
        assert_eq!(v["message"]["meta"]["work"]["session_id"], "s1");
        assert!(v.get("topic").is_none());
        let back = serde_json::from_value::<Item>(v.clone()).unwrap();
        assert_eq!(serde_json::to_value(back).unwrap(), v);
    }

    #[test]
    fn targets_and_requests_round_trip() {
        let req: FoldRequest = serde_json::from_value(json!({
            "message_ids": ["m1", "m2"],
            "into": {"new": {"name": "Website"}},
            "client_op_id": "op1"
        }))
        .unwrap();
        assert_eq!(
            req.into,
            Target::New {
                name: "Website".into()
            }
        );
        assert_eq!(serde_json::to_value(Target::Loose).unwrap(), json!("loose"));
        assert_eq!(
            serde_json::to_value(Target::Topic { id: "t1".into() }).unwrap(),
            json!({"topic": {"id": "t1"}})
        );
    }

    #[test]
    fn sync_frame_has_the_type_clients_listen_for() {
        let frame = SyncFrame {
            kind: SYNC_FRAME_TYPE.into(),
            thread_id: "th".into(),
            rev: 7,
            topic_ids: vec!["t1".into()],
        };
        assert_eq!(
            serde_json::to_value(frame).unwrap(),
            json!({"type": "topics:sync", "thread_id": "th", "rev": 7, "topic_ids": ["t1"]})
        );
    }

    #[test]
    fn view_defaults_to_no_cursors() {
        let view = MessagesView {
            contract: CONTRACT_VERSION,
            view: ViewKind::Flat,
            rev: 0,
            items: vec![],
            older: None,
            newer: None,
        };
        assert_eq!(
            serde_json::to_value(view).unwrap(),
            json!({"contract": 2, "view": "flat", "rev": 0, "items": []})
        );
    }

    #[test]
    fn a_topics_notes_and_note_requests_have_the_contracts_shape() {
        let page = super::super::notes::NotesPage {
            items: vec![super::super::notes::TopicNote {
                path: "Notebooks/a.md".into(),
                title: "A".into(),
                mtime: 60,
                source: super::super::notes::Source::Task,
            }],
            total: 4,
            partial: true,
        };
        assert_eq!(
            serde_json::to_value(TopicNotes::from(page)).unwrap(),
            json!({"items": [{"path": "Notebooks/a.md", "title": "A",
                "mtime": "1970-01-01T00:01:00+00:00", "source": "task"}],
                "total": 4, "partial": true})
        );
        let body: PathRequest = serde_json::from_value(json!({"path": "Notebooks/a.md"})).unwrap();
        assert_eq!(body.client_op_id, None);
        let body: CreateTopicRequest =
            serde_json::from_value(json!({"name": "Site", "client_op_id": "op"})).unwrap();
        assert_eq!(body.client_op_id.as_deref(), Some("op"));
    }
}
