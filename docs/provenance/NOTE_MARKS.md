# Note marks in the notes API

Each note in `GET /api/note` (a note and a folder's `entries`), `/api/vault-signals` and
`/api/pinned` carries, read from `note_provenance` (`hq_db::note_marks`):

- `written_by`: `you`, `hq` or `import`. It is `hq` or `import` only when a record exists for the
  exact version on disk (matched by hash). A note nobody recorded, or one edited outside HQ's tools
  since its record, is `you`, in lists, search and the dot alike.
- `review`: `new`, `changed` or `null`.
  - `changed`: HQ wrote the version and an earlier version was the owner's (typed, unknown or
    imported), skipping HQ's own versions between. It survives opening. It clears only on Keep
    (`POST /api/note/review` with `accepted`) or when the owner writes the note again (Undo).
  - `new`: HQ wrote it and no earlier owner version is recorded. Clears on `POST /api/note/seen`
    for that version; a later HQ write is new again. A first record cannot tell a new note from
    HQ's first edit of a note that predates provenance, so the latter reads as `new`.
  - Only the owner's `accepted` settles a mark. `reviewed`, `disputed` and `superseded` can be set
    by agents and change nothing here.
- `why`: "Saved from your chat, 10 Nov", "Saved for a task, ...", "Imported, ...".
- `turn`: the id of the owner's chat message whose turn wrote this version, or `null`. It is set
  only for a version written in a typed chat turn (a task's note, an import and a helper's note
  have none) and only while that message still exists. The runtime records it
  (`hq_db::turn_sessions`, from the saved message, never from anything the model sends): a typed
  turn runs in one session, provenance already names that session, and the table says which
  message began it. Links older than a year are dropped by the daily clean-up. The apps open the
  chat at that message from the `why` line.
- `tags`: the front matter `tags` list, read only. One parser serves every route: it reads up to
  64 KB, refuses front matter with YAML anchors or aliases, nesting deeper than 8, or more than
  64 KB (no tags), and compares tags whole and case-folded.

`POST /api/note/seen {path}` reads the path as `GET /api/note` does, needs a `.md` note (404
otherwise), refuses a note over 4 MB (413) and keeps one row per note; the row follows the note
through a link copy and a rename. `GET /api/vault-signals` also returns `has_new` (bool): whether
any note is `new` or `changed`, for the quiet dot on Vault.

`POST /api/note/trash/restore` answers `restored_to`: `original` (its own folder), `folder` (its
folder was removed; it went to the nearest folder that still exists under `Notebooks/`) or `vault`
(none survives; it went to the top of the notes, `Notebooks/`). A name taken by another note still
gets the pre-existing ` (restored)` suffix, and the note's provenance follows it.

`GET /api/note/trash` also gives each item `deleted_by`: `hq` when the deleting call came from HQ
(set by the runtime from who made the call, never from a note or an argument), otherwise `you`; an
item nobody recorded reads as `you`.

## The owner's Trash controls and earlier text

These routes are the owner's. No tool, helper or MCP call reaches them (a test scans
`hq-tools` and `hq-mcp` for their paths).

- `POST /api/note/trash/purge {path}` deletes one Trash item for good and answers `purged: 1`.
  The path must be a note under `_trash/<day>/Notebooks/` (400 for `..`, a leading `/` or a
  backslash; 404 when it is already gone, so a purged item cannot be restored). Its provenance,
  opened-mark and earlier-text rows go too, unless a live note has taken the name or another
  Trash copy of it remains. `note_purge_log` keeps one line, the path and the time, never any text.
- `POST /api/note/trash/empty` does the same for everything the Trash lists and answers
  `purged: N`.
- Provenance stores only the hash of a version, not its text, so HQ keeps the text it replaces:
  before an HQ tool changes a note, `note_prev` (`hq_db::note_keep`) keeps the previous text, one
  row per note, up to 64 KB (a larger note keeps none). When that text is HQ's own and not yet
  kept by the owner, the row is left alone, so it stays the owner's version from before HQ's first
  change. It is dropped when the owner keeps the change, when the note is deleted, and with the
  provenance records at purge. Any write by someone other than HQ (the owner's save, a restore) drops it,
  and so does an HQ write that did not go through a keeping tool, so a text older than the owner's
  current version is never served. It also expires after 30 days, and the table is held to 5 MB
  (oldest first) by the daily clean-up. The path HQ is about to write comes from the model, so
  `Recorder::before_write` itself requires a `.md` note the note tools may write, reached through no
  symlink, a regular file, and reads at most 64 KB + 1 byte. Only the latest HQ change can be undone. Covered writers: the
  write, append, patch and frontmatter tools and the shortcut note creator; the person facts
  tool, imports and link capture do not keep earlier text.
- `GET /api/note/version?path=&id=` returns `content` (the body), `hash` and `saved_at` of the
  text before HQ's version `id` (ids come from `GET /api/note/versions`). 404 for any other id,
  or when nothing is kept.
- `POST /api/note/restore-version {path, id}` writes that text back as the owner, so the
  `changed` mark clears and the note reads as `you`, and answers the new `hash`. It restores only
  while the note on disk is still exactly HQ's change `id`; otherwise it answers 409 ("The note
  changed since HQ's edit, so it was not rolled back.") and writes nothing. Reading, comparing,
  keeping, writing and recording happen under one shared per-note lock (`hq_vault::note_lock`),
  which the owner's own save, create, link and pin handlers, `note_review`, and HQ's note write,
  append, patch, frontmatter, pin, person-fact, import, link-capture, wikilink-repoint and
  nested-frontmatter-repair paths all take. Paths that only rename, move to or from `_trash/`,
  append without provenance, or run offline do not take it: `vault_move` on the moved note's
  source and destination (it only renames the file; referrers whose wikilinks are rewritten are
  locked one at a time), `vault_delete` (moves to `_trash/` without rewriting text), trash
  restore and purge in `note_trash.rs` (restore picks a free path without overwriting; purge
  removes trashed files), CLI `hq vault` commands, and `VaultLogShortcut` (append-only daily log
  with no `note_keep` or provenance). Once restored the kept text is gone, so a second call is 404.
- `POST /api/note/trash/empty` also answers `failed` (items it could not remove) and `success` is
  false when any failed. A purge re-checks the final file with `lstat` right before removing it
  and refuses a symlink; a window of a few instructions remains between that check and the
  removal.
- `deleted_by` is `you` only when the owner's own web handler deleted. A delete through any tool or
  MCP call, with or without an identity, reads `hq`.
- Reachability: tests send each of the four routes with no credential, a connector grant, and a
  Spark key (as bearer and `x-api-key`), on the main router and behind the paired-devices door, and
  expect 401, 403 or 404; the connector door's path test also covers them. When web sign-in is
  disabled (no web token) any local process can reach `/api`, as `DELETE /api/note` already could.

`GET /api/search` also takes `written_by=hq` (400 for any other value), `tag=<name>` (a whole tag,
any case) and `folder=<path>` (400 for `..`, a leading `/` or a backslash). The index narrows by
folder before the limit; a tag or `written_by` filter reads up to 500 index rows and checks each
note itself, and the file walk fallback checks each file before searching its text, so `limit`
counts only matches.

## What a reply changed

A reply to a typed message carries `meta.changed_notes` = `{count, paths, turn, items?}` when HQ wrote notes
while answering it: the count of notes (their latest version each) and up to five paths and `turn` (the id
of the owner's message that began the turn, which the reply's Undo is asked about), read from
`note_provenance` through the same turn link. A reply that wrote none has no such key. It lists
notes the turn wrote before the reply was saved; a note a detached or background part of the turn
writes later is not counted. Keep and Undo also stay on the notes themselves.

## One Undo for a reply

`GET /api/turn/undo?message_id=` and `POST /api/turn/undo {message_id}` take back what HQ changed
in the turn that the owner's message started. Both are the owner's: no tool, helper or MCP call
reaches them (the same reachability tests as the Trash controls cover them). The message must have
a turn link (404 otherwise).

The topic moves and Needs-you clears HQ made in the same turn are taken back by the same press.
The `topic_manage` and `inbox_clear` tools write one `turn_actions` row per action (migration 196;
the session is the runtime's own argument, never the model's, and only a typed chat turn has a turn
link to read it back through), and the reply's `changed_notes.items` counts them. A move is undone by
the topic Undo it already has (refused when a later move touched the same topics), a clear by the
Restore it already has (inside its 30 days). They go newest first. A bulk `sweep` is not recorded.
`GET` adds `others: [{kind, can_undo}]` and counts them in `total` and `undoable`; `POST` adds
`topics` and `restored` and counts every action it could not take back in `left`.

Each note the turn wrote is judged on its own, from its latest version in that turn:

- **Put back.** HQ's version is exactly what is on disk, the text HQ kept before its first unsettled
  change is tied to that version (`note_prev.for_hash`), and the record before this turn's first
  change is the owner's, an import or something the owner kept. Then the kept text is written back as
  the owner (as `restore-version` does), so the `changed` mark clears. When an earlier reply's
  unsettled change sits in between, this Undo leaves the note alone instead of also undoing that
  reply.
- **Remove.** HQ made the note in this turn (`note_born`, noted by the runtime when a note tool is
  about to write a path that does not exist, with that tool's session), it is under `Notebooks/`
  and still exactly HQ's version. It goes to the Trash, so Restore brings it back. A note the owner
  wrote to, kept or moved away since is not removed. A note HQ changed that has no kept text (over
  64 KB, or past 30 days) is never taken for a made one.
- **Left.** Anything else (edited since, kept, changed again by a later reply, no earlier text).

`GET` answers `{total, undoable, notes: [{path, action}]}` with `action` of `put_back`, `remove` or
`null`. `POST` answers `{success, put_back, removed, left}`; a second press finds nothing to do.
Each note is checked again under its note lock before it is touched.
