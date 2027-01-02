---
audience: owner
order: 89
summary: "Give one of your own apps a key to read chosen folders and send notes back, and nothing else."
updated: 2027-01-02
---

# Apps that read notes

Another app of your own, on the same device as HQ or on a phone or tablet that shows your HQ, can
read the folders you choose and send new notes back. It gets its own key. The key opens these
routes and nothing else in HQ: no chat, no tasks, no tools, no other note.

## Making a key

Settings, Apps that read notes. Give the app a name, tick the folders it may read, and choose the
folder it saves into (`Notebooks/Inbox/<name>` unless you change it). HQ shows the key once and
keeps only its SHA-256. Remove the key there and the app stops at once. Notes it sent stay. A key
shown as on hold is refused: remove it and make a new one. Keys go on hold when HQ is started from
a copy, which cannot know which keys you removed since. A planned move of HQ keeps them.

## What a key can do

- List and read the markdown notes in its folders and in its inbox, sub-folders included.
- Create a note, and one PNG picture beside it, in its inbox.
- Update a note it made earlier, as long as you have not changed it.

## What stays back

- A note marked `audience: private` or `visibility: private`, unless you ticked the box for
  private notes on that key.
- A folder that an `egress.rules` line keeps on this device. The app is named in a rule by its
  name as a slug (`Example App` is `example-app`), so `"Notebooks/Family = example-app"` lets it in
  and `"Notebooks/Family"` keeps it out. See `docs/security/EGRESS.md`.
- Hidden files, symlinks, files over 1 MiB and files that are not UTF-8.

What an app is given or refused is in the ledger (`hq egress`) as `app_notes`, under `app:<name>`.

## Where an app finds HQ

Only plain HTTP on loopback:

| Address | When |
|---------|------|
| `http://127.0.0.1:47470` | This device is showing another phone's HQ (a tablet that follows the hub). The HQ app must be running. |
| `http://127.0.0.1:5678` | HQ runs on this device. |

Any program on a device can listen on a port, so an app checks who answered before it sends its
key. `GET /api/app-notes/hello?key=<id>&nonce=<n>` needs no key. `<id>` is the twelve characters
after `hqx_`, and `<n>` is 32 random bytes in base64url without padding. The answer is
`{"v":1,"proof":p}`, where `p` is base64url, without padding, of

```
HMAC-SHA-256(SHA-256(key), "hq-app-notes-proof/1" || nonce bytes)
```

An app that gets no proof, or a wrong one, sends nothing. The proof stops a stranger who merely
holds the port. It does not stop one that forwards the question to the real HQ and reads what
follows, so this is no defence against a hostile app that is already running on the device.

A test value: the key `hqx_0123456789ab_AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8` with the
nonce `AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8` gives
`GEEd878IzVJkXNkWcd923iHHl6_A0aG4ulhqLXLl1Mo`.

## The routes

All but `hello` take `Authorization: Bearer <key>`. An error is `{"error": "..."}`.

### List

`GET /api/app-notes`

```json
{"v": 1, "folders": ["Notebooks/Ideas"], "inbox": "Notebooks/Inbox/Example App",
 "notes": [{"path": "Notebooks/Ideas/One.md", "hash": "<sha-256 hex>", "modified": 0, "size": 6}],
 "held_back": 0, "truncated": false}
```

The list is the whole set, at most 5,000 notes, with `modified` in milliseconds. Send the `ETag`
back as `If-None-Match` and an unchanged set answers `304`. An app compares hashes to find what
changed, and a path that is gone was removed, moved or taken out of scope.

### Read

`GET /api/app-notes/note?path=<path>` answers `{"path", "hash", "markdown"}`. A note outside the
key's folders, or held back, answers `404`, the same as one that does not exist.

### Send

`PUT /api/app-notes/inbox/<client_id>`

```json
{"title": "Meeting", "markdown": "...", "picture_png_base64": "..."}
```

`client_id` is 8 to 64 letters, digits or hyphens, made by the app and kept for the life of the
note. The markdown may be up to 512 KiB and the picture, which is optional, up to 4 MiB.

The file is named from the title of the first send and keeps that name.

HQ keeps the frontmatter fields `tags`, `type` and `audience` and drops the rest. It adds
`source: <name>` and `app_note_id`. Where the markdown says `![[picture]]`, or at the end if it
does not, HQ puts a link to the saved picture.

The answer is `{"path", "hash", "outcome"}`:

| Outcome | Meaning |
|---------|---------|
| `created` | A new note. |
| `unchanged` | The same send again. Safe to repeat after a dropped connection. |
| `updated` | The note was still as the app left it, so it was replaced. |
| `written_beside` | You changed the note in HQ, so the new text is a second note. Later sends update that one. |

`401` is a bad or removed key, `400` and `413` a send HQ will not take, `409` a note that changed
while it was being saved (send it again), and `503` a server that cannot take it now.

Notes an app sends count as imported, not as your typed words.
