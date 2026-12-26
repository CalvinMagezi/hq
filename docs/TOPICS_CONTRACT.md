---
audience: build
order: 40
summary: "The versioned wire contract for Topics: work stamp, mixed list, actions, sync, edit guard."
updated: 2026-12-22
---

# Topics: the client contract (version 2)

What the server sends and accepts for Topics, so the web and Android apps can be built against it
while the server is still being written. The design and the reasons are in the vault note
`Notebooks/Projects/agent-hq/Topics-Design-and-Build-Spec-2026-12-04.md`; this file is only the
wire. The Rust types are `crates/hq-db/src/topics/wire.rs`, and tests there pin each JSON shape.
If this file and those tests disagree, the tests are right and this file is the bug.

A topic is a view over messages. A message is never moved or copied. The word in the code and the
API is `topic`; `thread` already means a chat (`/api/threads`, `thread_id`).

**Version 2 (2026-12-22) changes one principle.** Version 1 said topics only cover the one main chat
and never change what the model sees. A topic may now have a chat of its own (section 11), with its
own history, running beside the main chat. The owner decided this. The main chat works as before.

## Rules for clients

1. **Ignore what you do not know.** Unknown fields, unknown item `kind`s and unknown `work.kind`s
   are skipped, never an error. Adding an optional field does not raise the contract version.
2. **Old server.** Ask `GET /api/topics/config` once per connection. A 404 means an old server:
   show the flat chat and no topic UI. `enabled: false` means the same, with the route present.
3. **Old app.** An app that never sends `view=topics` gets the flat chat it has today, byte for
   byte apart from the new `meta.work` field. Turning topics off for the whole install does the same
   for everyone.
4. **No jumping.** A drawn list must not reorder under the reader. Refetch on `topics:sync` and on
   reconnect, and keep the reader's place by `item_id`.
5. **Every route is behind the app lock and the Private gate** like the chat routes. A topic that
   reaches into a Private chat does not exist: topics only ever cover the main chat, which cannot
   be Private.
6. **Errors** are `{"error": "<code>"}` with the usual status. Codes are stable lowercase words
   listed under each route.

## Status by release

| Piece | Lands in |
|-------|----------|
| `meta.work` on messages, drive-on notice once per session | R1 |
| `GET /api/topics/config`, `view=topics`, topic routes, actions, `topics:sync`, edit guard, `topic` on the send frame | R2 |
| Search by `#tag` and topic, topic id on search hits | R3 |
| Quiet topics fold by themselves after `fold_after_minutes` away (`folded_by: idle`, a `job` event, Undo works, `topics:sync` follows); no wire change | R4 |
| The classifier (`topics.classify`, on unless switched off; runs only while the owner is away): loose read messages it is sure of are filed with `source: classifier`, and a new subject of six or more messages becomes a topic with an HQ-made name, folded at once as actor `hq` (Undo takes it back). It then leaves one notice, `meta.tidy` (section 9). `meta.fold_offer` is now written only by `topic_manage suggest` | R4 |
| `line` on cards and `summary` on a topic (a model writes them once a topic has been quiet 15 minutes; they appear on the next fetch, no sync frame) | R4 |
| `meta.from_topics` on a reply that read a topic with `topic_read` or `history_restore` (at most three, owner-visible names) | R4 |
| Settle (a topic quiet for `settle_after_days` goes back into the chat under `tag_header` items, its cards and markers go, `topics:sync` follows), bring back, `group` items for neighbouring quiet cards, `related` on a topic page (topics HQ's replies tied together) | R5 |
| HQ can tidy topics on request (`topic_manage`: fold, suggest, unfold, settle, bring back); every change is an event with actor `hq` that Undo takes back | R6 |
| Notes and folders on a topic: `notes`, `folders` on the topic page, add and remove a note, bind and unbind a folder, `topics` on a note and on a folder (section 10) | V3 |

Until a piece lands the route answers 404 (or the field is absent), which is the "old server"
case above, so a client built against this file works against every server in between.

## 1. The work stamp (R1)

Every message HQ writes about a piece of work carries `meta.work`:

```json
{ "work": { "session_id": "ses_1", "task_id": "tsk_9", "initiative_id": "ini_3", "kind": "driver_update" } }
```

* Each id is omitted when unknown. A stamped message has at least one id.
* `kind` is one of `driver_update` (the `Sent to ...`, `Left ... working`, `finished a turn` lines),
  `driver_reply` (the reply to a turn the driver started), `drive_on`, `task_done`,
  `coder_result`, `side` (an offer, reminder, watch or approval line about the work), `other`.
* **Group by `session_id`, else `task_id`.** Consecutive stamped messages with the same key are one
  live row (work row). A page boundary can fall inside a run: merge the run across pages.
* Old rows are backfilled from `meta.driver` and from notice subjects, so the stamp is on history
  too. Old fields (`meta.driver`, `meta.notice`) stay as they were.
* A message with `meta.notice` is an owner-facing line, never shown to a model. Draw it without the
  "What I did / What HQ used" footers.
* "HQ started driving a session for this chat" is a notice (`notice.kind = "drive_on"`,
  `notice.subject = <session_id>`) posted once per session; it carries a stamp with
  `kind: "drive_on"`.

The stamp is written whether topics are on or off. It changes nothing a flat client draws.

## 2. Config (R2)

`GET /api/topics/config`

```json
{ "contract": 1, "enabled": false, "fold_after_minutes": 60, "settle_after_days": 7 }
```

`enabled` is the owner's switch (config `topics.enabled`, or the owner's own pref). `PUT
/api/topics/config` with `{ "enabled": true }` sets the pref and answers the same body; it is an
owner action and is refused with 403 `owner_only` for any other caller. The other two numbers are
read-only here.

## 3. The mixed list: `view=topics` (R2)

`GET /api/threads/{thread_id}/messages?view=topics&limit=40&before=<cursor>|after=<cursor>|around=<message_id>`

Without `view=topics` the route is exactly today's flat array, paged by message ids. With it:

```json
{
  "contract": 1,
  "view": "topics",
  "rev": 42,
  "items": [ /* oldest first */ ],
  "older": "c1:...",
  "newer": null
}
```

* `view` is `"topics"` or `"flat"`. The server answers `"flat"` (every item a `message`) when
  topics are off, the chat is not the main chat, or nothing is folded. Draw whichever comes back.
* `limit` counts **visible items**, not messages (a card is one item for any number of messages).
  Default 40, at most 200.
* `older` and `newer` are opaque cursors. Pass `older` as `before` for the next older page and
  `newer` as `after` for the next newer page. `null` means there is no more in that direction. With
  neither parameter the page is the newest items.
* `around=<message_id>` returns the page that contains the item showing that message, and both
  cursors: the message itself, or the card or marker that hides it. Use it for deep links. To open
  a hidden message inside its fold, ask the topic (section 5).
* `rev` moves on every topic change. A `topics:sync` frame carries the new value; a client holding
  a smaller one refetches.
* Items sort by the time of the message they stand for. A card sits at its latest stretch.

### Items

Every item has `kind` and a stable `item_id`. Render by `item_id`.

```ts
type TopicRef = { id: string; tag: string; name: string };   // tag has no '#'

type Item =
  | { kind: "message"; item_id: string; message: StoredMessage; topic?: TopicRef }
  | { kind: "card"; item_id: string; topic: TopicRef; fold_id: string; count: number;
      first_message_id: string; last_message_id: string; first_at: string; undo_event?: number;
      stretches: number; line?: string; needs_owner: boolean; running: boolean; folded_at: string; last_activity_at: string }
  | { kind: "marker"; item_id: string; topic: TopicRef; fold_id: string; count: number;
      first_message_id: string; last_message_id: string; first_at: string; at: string }
  | { kind: "tag_header"; item_id: string; topic: TopicRef; at: string;
      message_count: number; settled_at?: string }
  | { kind: "group"; item_id: string; count: number; topics: TopicRef[]; fold_ids: string[];
      first_at: string; last_at: string };
```

* `message`: exactly the object the flat route sends (`message_id`, `role`, `content`,
  `created_at`, `meta`, marks), nested under `message`. `topic` is set when the message belongs to
  one (use it for a `#tag` label).
* `card`: a folded topic's latest stretch. `count` messages are hidden behind it. `stretches` is
  how many earlier stretches the topic has (each one a `marker` at its own time). `needs_owner`
  and `running` drive the card's state; a card that needs the owner is never inside a `group`.
  `needs_owner` means something waits on the owner himself, as the inbox counts it: an open card or
  question on one of the topic's tasks, or a blocked or review task assigned to or waiting on
  `owner`. A task an agent left blocked or in review is `open_work`, not `needs_owner`.
  `line` is one line of where the topic stands, under 100 characters, absent until a summary exists
  (and while the summary is out of date: a message left the topic or was deleted). `first_at` is when the
  stretch's first message was written. `undo_event` is the event that made the fold, present only
  while `POST /api/topics/events/{id}/undo` would still be accepted: draw "Undo" when it is there
  and not otherwise (a later action on the topic, or the undo itself, removes it).
* `marker`: an earlier folded stretch, one line at its own time (`first_at` to `at`).
* `tag_header`: above each stretch of a settled topic (R5), so its messages read under `#tag`.
  `message_count` is the topic's messages ("52 messages") and `settled_at` when it settled
  ("settled 19 November"); `settled_at` is absent while the topic is open.
* `group`: two or more neighbouring quiet cards (nothing waiting on the owner, no helper running)
  collapsed into one "N topics" row (R5). `topics` is at most three, newest first; `fold_ids` is all
  of them; `count` is how many topics; `item_id` is `group:<oldest fold id>`. A page always holds a
  whole run, so it may be a few items over `limit`, and a group is the same group on every page.
  A topic that settles loses its card and markers; its messages are plain `message` items and each
  stretch (a run of its messages with nothing else between) starts with a `tag_header` whose
  `item_id` is `tag:<first message id>`. The list is `view: "topics"` while any such header exists.

Accessibility is the client's: a card is a button with its state in the label, and colour is never
the only signal.

## 4. A topic's own messages (R2)

`GET /api/topics/{id}/messages?limit=40&before=|after=|around=` answers the same `MessagesView`
shape with `view: "topics"` and only `message` items, oldest first, covering every stretch of
the topic, including folded and settled ones. `{id}` is a topic id or any tag the topic has ever
had. Errors: 404 `unknown_topic`, 409 `topics_off`.

`GET /api/topics/locate?message_id=<id>` says what to open for a deep link (notification, reply
quote, star, shelf item, "From" chip):

```json
{ "thread_id": "main-id", "item_id": "card:f1",
  "topic": { "id": "t1", "tag": "website", "name": "Website" }, "fold_id": "f1", "settled": false }
```

`topic` is absent when the message is loose; `fold_id` is absent when nothing hides it. `item_id`
is the item that stands for the message in the mixed list: `card:<fold_id>` when the topic's
current card hides it, `marker:<fold_id>` when an earlier stretch does, else `m:<message_id>`.
To land on it, open the chat with `GET /api/threads/{thread_id}/messages?view=topics&around=<message_id>`
and scroll to `item_id`; open the card (`fold_id`) or the topic view when the owner taps it. An
unknown message is 404 `unknown_message`.

`GET /api/topics/{id}` is the topic's page:

```ts
type Topic = TopicRef & {
  state: "open" | "settled"; kept_open: boolean; initiative_id?: string;
  created_at: string; last_activity_at: string; settled_at?: string;
  message_count: number; folded: boolean; needs_owner: boolean; running: boolean;
  line?: string;          // one line of where it stands, by the same rule as a card's `line`
  open_work?: { title: string; status: 'blocked' | 'ready_for_review'; count: number };  // the task to name first, and how many are left
};
type TopicDetail = {
  topic: Topic; stretches: number;
  tasks: { id: string; display_id: string; title: string; status: string; needs_owner?: boolean; waiting_on?: string }[];  // the owner's first
  sessions: { id: string; name: string; state: string }[];
  pull_requests: string[];
  related: { topic: TopicRef; kind: string; score: number }[];   // R5
  summary?: string;                                              // R4
};
```

`GET /api/topics?state=open|settled|all&q=<text>&limit=50` lists topics for pickers (merge, move,
fold into). It is not a screen: topics are for finding and fixing, not a second chat list. It
answers `{ "topics": Topic[] }`, most recently active first.

## 5. Actions (R2)

All are `POST`, owner only, and answer the same body:

```ts
type ActionResult = {
  ok: true; rev: number;
  undo_event?: number;    // pass to POST /api/topics/events/{id}/undo
  topics: Topic[];        // the topics the action changed, as they are now
  fold_id?: string;       // the fold the action made
};
```

Any request may carry `client_op_id` (a client-made string, up to 64 characters). Sending the same
one again returns the first answer and changes nothing, so a retry after a dropped connection is
safe.

| Route | Body | What it does |
|-------|------|--------------|
| `POST /api/topics/fold` | `{ message_ids: string[], into: Target }` | Folds the messages into a topic. Loose ones join `into`; ones already in another topic stay there and are folded with it. |
| `POST /api/topics/{id}/rename` | `{ name }` | New name. The old tag stays as an alias. |
| `POST /api/topics/{id}/merge` | `{ into: topicId }` | This topic's messages and folds go to `into`; its tag stays as an alias. |
| `POST /api/topics/{id}/move` | `{ message_ids, to: Target }` | Moves messages out of this topic. `loose` takes them out of every topic. |
| `POST /api/topics/{id}/keep-open` | `{ kept_open: boolean }` | Stops it settling (and auto-folding). |
| `POST /api/topics/{id}/remove` | `{}` | Dissolves the topic. **No message is deleted**: they go back to loose in the main chat. |
| `POST /api/topics/{id}/bring-back` | `{}` | A settled topic returns as a card at the latest place; its history does not move. |
| `POST /api/topics/events/{event_id}/undo` | `{}` | Undoes a fold, rename, merge, move or removal. |

```ts
type Target = { topic: { id: string } } | { new: { name: string } } | "loose";
```

Messages must all be in the main chat, and not off the record (an off-the-record message is never
grouped): otherwise 422 `bad_messages`. A fold applies to the messages a topic already has as well:
ones that belong to another topic are folded with that topic, one fold per topic, and `fold_id`
is the target topic's.

A merged topic's tag, and any tag a topic had before a rename, keep resolving wherever a route
takes a topic id or tag. Removing or merging a topic never deletes a message. Removing the topic of
an initiative means that initiative does not get a topic again by itself.

Errors: 404 `unknown_topic`, `unknown_message` or `unknown_event`; 409 `topics_off`; 409 `changed`
for an undo when a later action touched the same topics (nothing was changed); 409 `already_undone`;
409 `not_settled` (bring back on a topic that is not settled); 422 `bad_name` (empty, or over 80
characters); 422 `bad_messages` (a message is not in the main chat, is off the record, or is not in
the topic it is moved from); 422 `bad_target` (`loose` for a fold); 422 `same_topic`.

A new topic made from `{ new: { name } }` gets a tag derived from the name (lowercase words joined
with `-`, suffixed `-2`, `-3` when taken). Names the owner types are the only names; HQ-made names
come with R4.

## 6. Sync (R2)

After any topic change the server broadcasts, like `sessions:sync`:

```json
{ "type": "topics:sync", "thread_id": "…", "rev": 42, "topic_ids": ["t1"] }
```

Refetch what you show. A client that reconnects refetches regardless. Every `MessagesView` and
`ActionResult` carries `rev`, so a frame whose `rev` is not newer than the one a client already
holds (its own action's echo, for one) needs no refetch.

## 7. Sending from a topic, and edits (R2)

The `chat` frame on the WebSocket gains two optional fields. Old servers ignore them.

```json
{ "type": "chat", "content": "…", "thread_id": "main-id", "topic": "website", "confirm_drop": false }
```

* `topic` is a topic id or tag: the message was sent from inside that topic. The server files the
  message and HQ's reply in that topic. The chat is still the one main chat and the model's history
  is the same; a topic changes where a message is filed, not what HQ sees.
* **Edit and regenerate** (`replace_from`) delete every later message in the one chat, across
  topics. The server guards this:
  * With `topic` set, or from a message that belongs to a topic, the edit is refused: `chat_rejected`
    with `reason: "edit_blocked_by_topics"`.
  * In the main chat, when later messages belong to topics, the first try is refused with
    `reason: "edit_drops_topic_messages"` and `affected: { messages: n, topics: TopicRef[] }`;
    sending again with `confirm_drop: true` goes through.
  * `GET /api/threads/{id}/edit-impact?from=<message_id>` answers `{ messages, topics }` for the
    same question ahead of time, so the app can warn before the owner sends.
  * Nothing changes when topics are off.

A queued message (the phone's send queue) keeps its `topic`; if the topic was merged meanwhile,
the server follows the alias.

## 8. Search (R3)

`GET /api/threads/search` gains, while topics are on (nothing changes while they are off, and a
`#word` is then just a word):

* `topic=<id or tag>`, and `#tag` anywhere in `q`: only messages filed in that topic (a renamed
  or merged topic's old tag works). A `#word` that names no topic stays part of the words. A `topic`
  that names no topic finds nothing rather than everything. A query that is only a `#tag` lists the
  topic's newest messages (`q` may then be empty when `topic` is given).
* `in_topics=1`: only messages filed in some topic, wherever they were written: what the Topics page
  finds under "Said in a topic". An older HQ ignores it, so a client also drops hits with no `topic`.
* each message hit gains `topic?: TopicRef`, when it is filed in one.
* the response gains `topics: TopicHit[]`, beside `matters`, at most 8:

```ts
type TopicHit = { topic: TopicRef; state: "open" | "settled"; message_count: number;
                  match_count: number;       // matching messages in the topic; 0 when only its name matched
                  last_activity_at: string; settled_at?: string };
```

Most matches first. A topic is listed when it holds matching messages or its name or tag holds
every word typed. `match_count` counts across the whole topic, not just the hits returned, and is
not narrowed by a `topic` filter.

## 9. Reserved fields (R4 and later)

* `meta.from_topics: TopicRef[]` on an assistant reply that used another topic: draw a "From
  <name>" chip, and offer "Continue there" (open that topic).
* `line` on cards, `summary` on topic pages, `related` on topic pages.
* `meta.tidy: { messages: number, topics: number, undo_events: number[] }` on a notice
  (`notice.kind` `tidy`): one line, "Tidied N messages into M topics while you were away", written
  after the quiet-time tidy-up has been still for ten minutes or when the owner is back. It is plain
  text for a client that does not know the field. `undo_events` are the topic events Undo takes
  (`POST /api/topics/undo`); the topic cards carry the same Undo.
* `meta.fold_offer` (written by a tool in R6; the classifier used to write it): an assistant message that offers to fold a new subject carries
  `{ name: string, message_ids: string[] }` in its meta. `name` is HQ's proposed topic name (1 to
  80 characters, shown as text and never trusted as anything else), `message_ids` are main-chat
  messages on the record, oldest first. The client draws "New subject. Fold "name" (N messages)
  into a topic?" with Fold and Not now. Fold calls `POST /api/topics/fold` with
  `into: {new: {name}}` and those ids. "Not now" is remembered on the device per name; the server
  does not track it. Optional and ignored by clients that do not know it.

Do not rely on them before the release that lists them.

## 10. Notes and folders (Vault V3)

A topic can hold notes of the vault. This is for the Vault's topic chips and topic page; nothing in
the chat changes, and a model is never shown a note title or path through a topic (the topic index
in the prompt is unchanged). All of it is additive, so the contract stays version 1: an old server
has no `notes`, an old client skips them.

**How a note joins a topic.** Never by guessing from its words. Three ways, and a note may be in
several topics (unlike a message):

* `task`: a task of the topic's initiative links the note (`task_links` kind `vault_note`). Tasks of
  topics merged into this one count too.
* `folder`: the note sits in a folder the owner bound to the topic, or below it.
* `owner`: the owner added it by hand.

A note that is in by more than one way shows its strongest source, `owner` then `task` then
`folder`. **An owner's removal is remembered:** a note the owner removed stays out of that topic
even though its task or folder would bring it back, until the owner adds it again. Editing a note
never moves a topic's activity or stops it settling, and a settled topic keeps its notes. Merging
topics carries the owner's notes, removals and bound folders to the topic merged into, and Undo
restores them. Removing a topic hides its notes with it (they come back on Undo). A moved or
renamed note keeps its place (the vault's own move updates the topic's record and the tasks'
links). A note the vault no longer holds is not listed.

```ts
type TopicNote = { path: string; title: string; mtime: string; source: "task" | "folder" | "owner" };
type TopicNotes = { items: TopicNote[]; total: number; partial: boolean };
```

`partial` is true while the vault's note index has not finished its first full pass (a fresh update
or a rebuilt database): folder and task notes may be missing, and the owner's own are not. Show
what is there and fetch again later. Items are newest first (`mtime`).

* `GET /api/topics/{id}` gains `notes: TopicNotes` (the first 20) and `folders: string[]` (vault
  paths such as `Notebooks/Projects/Site`, sorted).
* `GET /api/topics/{id}/notes?limit=50&offset=0` pages the same list (`limit` at most 200).
* Actions, owner only, each answering `ActionResult` and each an event Undo takes back:

| Route | Body | What it does |
|-------|------|--------------|
| `POST /api/topics/{id}/notes/add` | `{ path }` | The owner puts the note in the topic. Clears an earlier removal. |
| `POST /api/topics/{id}/notes/remove` | `{ path }` | Takes it out, and remembers that, whichever way it was in. |
| `POST /api/topics/{id}/folders/bind` | `{ path }` | Every note in the folder and below belongs to the topic. |
| `POST /api/topics/{id}/folders/unbind` | `{ path }` | Stops that. Notes the owner added stay. |

  A path must be a note (`.md`) or a folder under `Notebooks/` that the Vault shows the caller (a
  folder must exist to be bound); anything else is 422 `bad_path`. `Notebooks` itself cannot be bound. `notes/add` for a note the vault does not hold is 404 `unknown_note`. Binding a folder
  already bound, or adding a note already in by hand, changes nothing and still answers ok.
* `GET /api/note?path=` and the folder listing (`GET /api/note?path=<folder>`) gain
  `topics: TopicRef[]` while Topics is on (absent otherwise): the topics, open or settled, the note
  belongs to, or the folder is bound to directly or through a parent folder. The folder listing
  carries it for the folder itself, not for each entry. At most five, most recently active first.
  Removed and merged topics are never listed. A note or folder the Vault itself would hide from the
  caller (Lite hides HQ's own folders) never appears through a topic either.
* Every one of these routes is behind the app lock and the Private gate, like the rest.
* New topic for a folder: bind to a topic that exists, or make one first with `POST /api/topics/fold`
  (`into: { new: { name } }`) from the chat. A topic with no messages (made by `POST /api/topics`
  with `{ name }`, owner only, answering `ActionResult`) is allowed for this: it is the way to give a
  folder a subject. It settles like any other after `settle_after_days` of no chat activity, and
  its notes stay.

The web Vault (`apps/hq-web`) builds the topic row on its home from `GET /api/topics?state=open`
(newest activity first), and a topic's page from `GET /api/topics/{id}` with the routes above. A
`#tag` typed in its search finds the topic with `GET /api/topics?q=`, takes the notes from
`GET /api/topics/{id}/notes` (narrowed on the client by any words that follow the tag) and the
messages from `GET /api/threads/search?q=%23tag...`, which already reads a leading `#tag`. No field
was added for any of it.

Not in this release: related notes. It is its own change to this section.

## 11. Topic chats

A topic may have one chat of its own: an ordinary chat thread, so a long piece of work does not
queue behind the main chat. It is made only for a topic that already exists, is never Private or
archived, and is not listed by `GET /api/threads`.

| Route | Answer |
|-------|--------|
| `POST /api/topics/{id}/chat` | `{ thread_id, topic_id, created }`. Makes the chat on first use. 409 `topics_off`, 404 `unknown_topic`. |
| `GET /api/topics/{id}` | gains `chat { thread_id, running, needs_owner, last_reply_at, unread }`, absent when the topic has no chat. `unread`: HQ answered there since the owner last had that chat on screen, on any device. |
| `GET /api/topics` | each topic that has a chat carries the same `chat`, and the response says so with `chats: true`. Without it (an older HQ) read `?has_chat=1` too. |
| `GET /api/topics?has_chat=1` | only topics with a chat, each with `chat`. |

* **Sending** is the ordinary `chat` frame with the topic chat's `thread_id`. Its turns run at the
  same time as the main chat's. An app that does not know this keeps sending to the main chat with
  `topic`, exactly as before.
* **Reading** is `GET /api/threads/{thread_id}/messages`, the flat list. The topic's own page
  (`GET /api/topics/{id}/messages`) shows what was filed from the main chat and what its chat holds,
  in time order. The main chat's list shows nothing of a topic chat.
  An app opens a topic on that whole conversation, at its newest message, with the box under it:
  what was said in the main chat stands among the chat's own messages, and edit and regenerate stay
  off for it.
* **Filing.** Everything written in a topic chat is filed in its topic, except messages off the
  record.
* **Frames.** `turn_start` and `turn_end` of a topic chat carry `topic_chat { id, tag, name }`.
  (`topic` on `turn_start` keeps its meaning: the topic a sent message was filed in.)
* **What the model sees.** The chat's own history, plus a short brief about the topic: its name,
  where it stands, open tasks, reminders and notes. In front of the history, one message with what
  was said about the topic elsewhere (mostly the main chat), the newest 16 messages at most: the
  owner's words and HQ's replies that read nothing from outside. Replies that did are counted and
  left to `topic_read`, so opening a topic chat never taints it. Nothing else of the main chat.
  Work started from a topic chat (a helper handed a task) reports into that chat.
* **What reports back.** What a topic chat starts that ends later comes back to it: a background
  command's last line, what a pull request watch or a watch found (and the turn a watch asked for),
  and work parked until a computer is connected. Started anywhere else, or from the chat of a topic
  removed since, it goes to the main chat.
* **Allows.** Folder, command and site allows given in the main chat or a topic chat apply to all of
  them, and they share one cap on waiting requests. Every other rule stays per chat, including what a
  chat has read from outside: a topic chat that reads a web page does not mark the main chat.
* **Seen.** The `presence` frame names the chats on screen in `chats`: thread ids, or `main` for the main
  chat (a frame without it means the main chat). A topic's answer is seen once its own chat was named;
  the topic then stops being `unread` everywhere, by a `topics:sync`.
* **Notices.** `reply_notice` carries `topic { id, tag, name }` when the answer came in one topic's chat, so a
  tap opens that topic. Several chats in one notice carry none.
* **Requests.** An item of `GET /api/notifications` raised in a topic's chat carries `chat_topic
  { id, tag, name }`, which the card names.
* **Last words.** `GET /api/topics/{id}` carries `recent`: up to three messages `{ message_id, role, text,
  created_at }`, oldest first and cut short, while the topic's own chat is empty and something was said
  about it elsewhere. Absent otherwise.
* **Ready messages.** The same answer carries `starters { items, after }`: one to three messages the owner
  may want to send, in full. A tap sends an item as it is, as an ordinary `chat` frame. They stand only
  while `after` is still the newest message of the topic's chat (absent: the chat is empty); an app that
  has seen a newer one hides them, and hides them beside a reply's own `quick_replies`. Absent while the
  chat had a message in the last six hours. No model runs to make them on this request.
* **Merge and remove.** A merged topic's chat keeps working as part of the topic that took it in. A
  removed topic's chat is a plain chat until Undo brings the topic back.

**Passing work on.** In the main chat, `send_to_topic { topic | new_topic, prompt, offer? }` hands work
to a topic's chat, making the chat if needed. A reply already running there takes the prompt as a steer.
`new_topic` names a topic to make first; a name that only repeats an existing topic's goes to that one.
With `offer: true` nothing is sent: the reply carries a card that asks.

* Listed only on a turn the owner typed in the main chat (or a relay, which is the main chat). A
  topic chat, a helper, a routine and a question from another program do not have it. It is refused,
  with no approval card, once the main chat has read outside text, and for a message off the record.
* The topic chat's turn has the owner's approvals and allows, and no tool that changes HQ itself.
* When that reply ends, one assistant line is posted in the main chat, `#tag: ...`, with
  `meta.topic_rollup { topic_id, tag, name, thread_id, message_id }` and `for_owner: true`. It quotes
  the reply's first line (200 characters) only when the replying turn read no outside text. A reply
  that leaves an approval waiting posts `waiting for your OK` and reports again when it ends.
* A reply that fails, is stopped, or is cut off by a restart says so in its line.

**Cards.** A reply that used it carries `meta.topic_cards`, at most three of

```json
{ "kind": "sent" | "offer", "name": "Website", "topic": { "id", "tag", "name" }, "prompt": "...", "answer": "taken" | "declined" }
```

`topic` is absent on an offer to start one that does not exist. `answer` is absent until the owner answers
an offer. Draw `sent`, and an offer that was taken, as a way into the topic's chat; an offer with no
answer with its whole prompt and two buttons; a declined one not at all. An entry of another `kind` is
skipped but keeps its place, since a card is named by its index. A `meta.topic_rollup` line gets the same
way in.

| Route | Answer |
|-------|--------|
| `POST /api/topics/cards/{message_id}` `{ index, take }` | `{ ok, topic, thread_id }`; `take: false` answers `{ ok }`. Sends the saved prompt, never words from the app. 404 `unknown_card`, 409 `answered_already` (one device answered first), 409 `topics_off`. A `topics:sync` follows, so other devices read the reply again. |

**Helpers from a topic chat.** A helper started in a topic chat is that chat's: it reports there.
There is one ceiling for all chats (`agent_host.max_live_helpers`, 20) and no share per topic. A
start past it waits in line: the chat says "Waiting for a helper slot (20 in use)", and when a slot
frees HQ runs the start by itself, exactly as it was asked and under the same sandbox rules, then
says so in that chat. Stop on the chat or Stop everything drops what waits. HQ gives up after a day.
Two starts are not kept and only get a "Start it" reply when a slot frees: one said off the record,
and one without its sandbox. A line owed to the main chat waits while the topic chat's helpers are
at work or still in line.
