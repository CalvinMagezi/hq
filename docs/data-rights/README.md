# Where a copy of a customer's name can be

`hq-rights` keeps this list in code (`crates/hq-rights/src/places.rs`, `PLACES`) and
`crates/hq-rights/tests/places.rs` fails when this table and the code disagree. A place is **counted**
when the read-only scan reads it and **not seen** when it is outside what HQ can reach.

The scan changes no file, name or database content. It counts, per place, where the name appears: in
database columns (every table, found from the schema at run time, search indexes and generated
columns included; text, integer and real values), in text and binary files, and in file and folder
names. Reports hold counts and place keys, never the name, a path or a file's content. Reading a
file can still change its access time.

The crate has no dependency, direct or through another crate, on an HTTP client, an async runtime
or a model-facing crate (`tests/boundary.rs` walks the whole closure of its normal dependencies in
`Cargo.lock`). `hq-backup` is a dev-dependency only, to check the copy of the backup-name rule.

## Is the answer complete?

A zero means nothing unless `ScanReport::complete()` is true. It is false when any look was skipped
or failed, and the report counts each kind: a root that is missing or cannot be resolved, a folder
that cannot be listed, an entry that cannot be examined (its name is still checked), a folder deeper
than 64 levels, a pipe, socket or device, a file that cannot be read, a table that cannot be read, a
database that is missing, linked or not a regular file, a database with a `-journal` or an
unreplayed `-wal`, and a side file that appeared or vanished during the scan. A file is skipped as a backup only when its name is a scheduled backup's name and it starts
with the backup archive header (`HQBACKUP`); those are counted apart and not counted against it,
because they are encrypted and nothing can be found in them.

A root inside another root is walked once, as itself, and left out of the outer walk. Memory does not
grow with the number of files.

## What the scan cannot see

- Spellings searched: the name as typed, JSON-escaped, URL-encoded (`%20` and `+`) and slugged
  (hyphen and underscore), ASCII case-insensitive. In files, each is also searched as UTF-16 little
  and big endian. Names under 3 characters are refused.
- Not found: nicknames, typos, other Unicode case, other Unicode normalization (a name typed with a
  composed accent against a decomposed one), a name split across lines, and UTF-16 inside database
  values.
- The scan checks no word boundary: a short name also counts inside longer words. `locate` does
  check word boundaries (Unicode aware) and counts hits inside longer words apart.
- Binary files are searched as raw bytes only. A name inside a compressed or encrypted file (a
  workbook, a PDF, a backup) is not found.
- Binary values in database columns are not read, and a table whose module is not built in is counted
  as unreadable.
- Links inside a folder are never followed, so a file reached only through one is not counted.
- A file is skipped as a backup only when both its name and its archive header match; a renamed or
  copied backup is read as bytes and shows nothing.
- A very large database value is copied a few times in memory while it is searched.

## Places

| Key | Place | Scan | What it holds |
|---|---|---|---|
| `database` | The database | counted | Every text column of every table in vault.db, search indexes included, and the raw bytes of the database file, its -wal and its -shm. |
| `search_state` | Web search state | counted | The search_state.db file in the HQ home folder, read as bytes. A hit is reported as a binary file. |
| `embedding_dbs` | Embedding files | counted | Files under the vault's _embeddings folder, read as bytes. A hit is reported as a binary file. |
| `books_ledger` | The books | counted | The customers and ledger notes under _data/books, including prose typed into them. |
| `books_temp` | Books lock and temporary files | counted | The books lock file and any half-written temporary copy of a note left by a crash. |
| `books_exchange` | Published workbooks and their snapshots | counted | Snapshots under _data/books/exchange, and workbooks published into the vault. A workbook is a zip file: its name is checked and its bytes are searched, but a name inside its compressed cells is not found. |
| `books_originals` | Original documents | counted | Files kept per customer under _data/books/originals. Every file is searched as bytes; a name inside a compressed or image file, such as a PDF, is not found. |
| `notes` | Notes | counted | Everything under Notebooks, file and folder names included, insight notes too. |
| `brand_kits` | Brand folders | counted | Notebooks/Projects/<project>/Branding, where letterheads and brand settings live. |
| `threads` | Chat transcripts | counted | The _threads folder, active and archived, which is never trimmed. |
| `system_notes` | System notes | counted | The _system folder: memory summary, user model, notification and decision logs, pending email. |
| `graph` | Concept pages | counted | The _graph folder and its archive, which is never pruned. |
| `archive` | Archive | counted | The _archive folder: imported originals and archived memories. |
| `trash` | Trash | counted | The _trash folder, kept for 30 days. |
| `spill` | Spilled tool output | counted | Full tool outputs under _data/spill, kept for 7 days. |
| `mailboxes` | Mailboxes and events | counted | The _mailboxes and _events folders. |
| `exports` | Exports and outputs | counted | The Exports folder and _system/outputs. Every file is searched as bytes; a name inside a compressed or image file, such as a PDF, is not found. |
| `media` | Uploads and media | counted | The _media folder: chat uploads and chat-app media. Every file is searched as bytes and its name is checked; a name inside a compressed or image file is not found. |
| `suite` | Suite storage | counted | _data/suite and _media/cas. Every file is searched as bytes; a name inside compressed content is not found. |
| `vault_other` | Anything else in the vault | counted | Every other file and folder under the vault root. |
| `service_logs` | Service logs | counted | The log folders the caller names (the agent, host and bridge logs). Raw chat text can appear in them. |
| `home_logs` | HQ home logs | counted | The logs folder under the HQ home folder, such as the web log. |
| `home_run` | HQ home run state | counted | The run folder under the HQ home folder, such as the host session file. |
| `home_other` | Anything else in the HQ home folder | counted | Configuration and other files in the HQ home folder. |
| `backups` | Backups | not seen | Backup files are encrypted. A file with a scheduled backup's name and the backup archive header is not opened by the scan; a renamed or copied backup is read as bytes and shows nothing. Older backups keep a copy until newer ones replace them. |
| `backup_keys` | Backup key files | not seen | A key file made from a backup phrase holds a derived key, not the words or any name. It cannot show a name and is not read for one. |
| `update_snapshots` | Update snapshots | not seen | A copy of the database taken before an update or a restore lives outside the folders the scan is given. |
| `suite_copies` | Suite cold storage and peer copies | not seen | Copies the Suite sends to a cold-storage folder or a peer are outside the folders the scan is given. |
| `paired_machines` | Paired machines and phone exports | not seen | Another machine, a phone export or a safe-mode zip holds its own copy. HQ cannot reach it. |
| `phone_files` | Phone capture files | not seen | The phone app keeps sent.json and outbox.json in its own storage, outside this machine. The scan cannot reach them. |
| `phone_storage` | Other phone app storage | not seen | Saved copies, drafts and exported notes on a phone are outside this machine. |
| `browser_caches` | Browser caches | not seen | Each browser that opened the web app keeps its own offline cache. The scan cannot see a browser. |
| `model_providers` | Model providers, chat apps and email | not seen | What was sent to a model provider, a chat app or an email service stays with them. |
| `other_tools` | Other tools' own stores | not seen | Other coding tools keep their own transcripts and databases. They are not HQ's and are not given to the scan. |
| `sync_tools` | Sync tools | not seen | A sync tool pointed at the vault copies everything, including the private _data folder. HQ has no sync of its own and cannot see that tool's copies. |
| `disk_remnants` | Disk blocks and swap | not seen | Freed disk blocks and swap can keep old bytes. Full-disk encryption is the answer. |
| `push_services` | Push services | not seen | A notification payload queued for the owner's phone or browser goes through the push service of the platform vendor, which HQ cannot see into or clear. |
| `temp_folders` | System temporary folders | not seen | Tools run by an agent can leave scratch files in the system temporary folder, which is outside every folder the scan is given. |
| `os_copies` | Copies kept by the operating system | not seen | Search indexes and previews, the system trash, snapshot and backup history, shell history, and the git history of a vault kept in git hold their own copies, which the scan cannot see or clear. |
| `other_spellings` | Other spellings | not seen | Only the name given is searched, ASCII case-insensitive, as typed and in its JSON, URL and slug spellings (and UTF-16 in files). A nickname, a typo, a differently composed accent (NFC against NFD), a wrapped line or a non-ASCII case variant is not found. |

## How the database is opened

Opening a WAL database can itself write: a read-only connection creates a missing `-wal` and
`-shm`. So the scan chooses how to open from the side files that exist:

- A `-journal` exists: the table pass is skipped (`skipped_hot_journal`). A hot rollback journal can
  only be replayed by a writer, and `immutable=1` would ignore it.
- `-wal` and `-shm` both exist (a running HQ, or a crash): a plain read-only connection, never
  `immutable`, which would tell SQLite nothing can change and let it ignore the WAL. It reads through
  the WAL like any reader and cannot write the database or the WAL. SQLite may touch the `-shm`
  file, where read marks live (and rewrites it when it recovers a crashed WAL), and no other file.
- A `-wal` with data but no `-shm`: the table pass is skipped (`skipped_unreplayed_wal`), because
  reading it would create a `-shm`. The raw bytes of the WAL are still counted.
- Otherwise: `immutable=1`, so SQLite makes no side file. A writer starting during the scan could
  make that read inconsistent.

Known race: the mode is chosen from a stat, then the file is opened. If HQ stops in between and
removes its `-wal` and `-shm`, a plain read-only open creates empty ones; if HQ starts, an immutable
read can be inconsistent. The scan compares the side files before and after and sets
`side_files_changed` (so `complete()` is false), but cannot prevent it. The comparison is by file
identity, so a replaced file is seen on Unix; elsewhere only appearing or vanishing is.

`tests/scan.rs` and `tests/gaps.rs` prove the database and the `-wal` are byte-identical after a scan
of a database a writer still holds open or a crash left, that a scan of a cleanly closed database
leaves every file hash and the list of files unchanged, and that no file's modification time moves
(except the `-shm`).

The file pass also reads the raw bytes of `vault.db`, its `-wal` and its `-shm` as binary files, so a
copy that only a free page or an old WAL frame still holds is counted as a binary hit.

The `immutable=1` URI is built for Unix paths (raw bytes, percent-encoded). A Windows form is written
and not run.

## Erasing one customer

`erase_subject(roots, id, typed_name)` removes only what HQ can remove exactly: the customer records
in the books. Nothing calls it yet, so no screen or command shows it.

**Removed:** the customer's line in `customers.md`, every ledger row naming the customer, the stale
temporary copies of the two notes, and every file under `_data/books/exchange`. The customer must be
listed and the typed name must match (trimmed, ASCII case-insensitive), or nothing changes. If the
customer is already gone, a call only lists and reports.

**Only listed:** everything else that mentions the person. `locate` returns, in memory only, the files
(by path under a root), notes, chat threads, memories, tasks and reminders that hold the name as a
whole word, so the person can edit or delete them. Database files, search indexes, embeddings, logs
and run state are counted and never listed. HQ never rewrites, renames or deletes free text, notes,
other database rows, files or logs. The list holds names in paths, so it is never written to disk.

**Published workbooks:** erasing one customer removes every snapshot, so HQ forgets all published
ledger workbooks, not only this customer's. Each must be deleted or published again by hand. The
report counts the workbooks the snapshots named, and a count of 0 does not mean none exist.

**Outcomes:**

- `Remaining`: the customer records are gone (or already were) and everything HQ can open was looked
  at. This is the normal result, not a failure, and it does not say the person is gone everywhere.
- `Incomplete`: something could not be read or looked at (an unreadable book line, snapshot, folder or
  table, no database root, or a failed second look).

There is no "verified" outcome: HQ cannot prove a person is gone from compressed files, other letter
case, renamed backups or the places in the table above that it does not see. Once the books have
changed, a failed second look still gives a report; only a removal that itself fails part way is an
error, and it is safe to run again. An id the books never issued is refused. Rows left behind a
customer line someone deleted by hand are not removed: the result is `Incomplete`.
