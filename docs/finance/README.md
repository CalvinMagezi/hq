# Personal finance from mobile-money messages

`hq finance` turns the MTN and Airtel transaction messages you choose to export into a ledger you
review, on your own machine. This page describes where a copy of your data can be and what keeps
it from going further. On Android, automatic import is off until you turn it on in Finance settings.

## The flow

1. You export messages to a JSON file (a list of `sender`, `date`, `body`). You pick the file.
2. `hq finance import <file>` parses each message into a draft and adds the new ones to
   `_data/finance/ledger.md` in your vault, which is a Sheets note.
3. You open the note in Sheets, set each row's category and flow, and change `status` to
   `confirmed`. Only confirmed rows are totalled.
4. The tiles and chart in the note are computed by the Suite.

## The payee column

Each row carries `payee`: a code for who was paid or who paid, not the name or number. It is an
HMAC-SHA256 (16 hex characters) keyed with this install's secret (`approval.key`, beside the config
file, outside the vault). Phone numbers are few enough to guess from a plain hash, so the key
matters. A draft whose payee you have confirmed before arrives with that category filled in; it
stays a draft until you confirm it. Importing again fills the code on older rows, adds the column
to an older ledger, and never changes a confirmed row's category. If the key is lost, or the vault
is restored on another install, old codes stop matching new ones.

## From the phone

Ask HQ in the phone chat where your mobile money went, and HQ calls `finance_import_messages`.

1. The tool is a `Modify`, so you are asked to approve every import. The approval line says what
   will be read: your MTN and Airtel Money transaction messages, from the last N days or since the
   last import.
2. The phone reads only the senders in `hq_finance::parse::TRANSACTION_SENDERS`. The query names
   them, so no other message is loaded.
3. The phone posts the messages to `POST /api/finance/import/{action_id}`. The id is random, single
   use and valid only for an approved, acknowledged action. The route drops any sender the action
   did not name, drops one-time-code messages (those that start with the `<#>` marker) before parsing, adds
   new rows to the ledger and settles the action with five counts. The import also counts the
   codes it dropped and the allowlisted messages it could not read as a transaction
   (`Receipt::one_time_codes` and `unreadable`); the chat reply keeps its five counts.
   A code message without the `<#>` marker is not detected as a code: it parses to nothing, so it
   is counted as unreadable and never stored. A transaction with `<#>` later in its text is a
   transaction. `unreadable` also counts promotions and notices, so it is not a parser health
   signal on its own. The phone does not filter codes: the server drops them.
4. The model is told the counts and a link. It never sees a message, an amount or an id.

The first time, the phone has no permission to read messages. Android grants it only from
Settings, Finance: the chat answers `not_set_up` or `permission_missing` and points there. It is
never requested in the middle of a chat.

### Automatic import and review on Android

In Settings, Finance, turn on **Import automatically** after enabling Finance and granting SMS
access. While the HQ app process is running, it checks the allowlisted inbox at startup and after
SMS changes. Automatic and approved imports share a saved import mark. An unsuccessful upload
leaves that mark in place so the phone can retry.

Open **Review drafts** from Finance settings to change categories or flows, then confirm a single
row or explicitly confirm a selection. Tap a row to see its original message, when that transaction
ID can be found among the provider's allowlisted senders on the phone. The phone reads the message
for that view only. Review does not send the original message to HQ.

## The owner's routes

Three routes serve the phone's automatic import and review screen. None is a tool, so no model can
call them, and all three refuse API keys (the MCP key included) and a server with no web sign-in.

- `POST /api/finance/auto-import` takes messages and answers with counts. The senders are fixed on
  the server; the request cannot name more.
- `GET /api/finance/review` returns the draft rows: date, amount, ids, category, flow and the payee
  code, never a name, number or message. The answer is marked `no-store`.
- `POST /api/finance/review` changes category, flow or status, row by row. A row in which any cell
  changed since it was shown is reported `stale` and left alone. Row keys hold transaction ids, so they travel in
  the body, never in a URL.

Every ledger write, these and the Sheets routes alike, holds the same note lock. A ledger whose
sheet cannot be read is refused with `ledger_unreadable` and left as it is.

## Reminders

Once a week, a person who has a ledger gets one inbox item with two numbers: how many rows wait for
review, and how old the newest transaction is (daemon task `finance-nudge`, off with
`daemon.finance_nudge: false`). The reminder reads counts from the ledger and never imports
messages. The item is device-only, so no push service
carries it. A person who never imported is never reminded.

## Where a copy can be, and why it goes no further

| Place | Holds | Kept closed by |
|-------|-------|----------------|
| The phone's message store | Raw messages | Read-only: only the allowlisted senders are queried, and the app keeps no copy |
| The import requests | Raw messages, in transit to HQ | A single-use action id or the owner's sign-in, signed-in routes only, the MCP key does not pass, body size capped, body not logged. If HQ runs on another machine they cross your paired link, not the internet |
| The export file | Raw messages | You made it and you delete it. HQ never copies it |
| `hq-finance` | Parsed drafts in memory | The crate has no dependency on a model, vault, database or network crate (`tests/boundary.rs`) |
| `_data/finance/ledger.md` | Amounts, dates, ids, and a keyed code per payee. No names or phone numbers: they are turned into the code in memory and dropped | `_data` is a private vault folder: `vault_read`, `vault_list` and the other read tools refuse it, and the vault listing skips it |
| Search and embeddings | Nothing | The full-text index refuses any `_data` path, even one saved in the note editor, and the index reconcile walks `Notebooks/` only (`hq-db/src/search/reconcile.rs`), the vault note walker skips `_data` (`hq-vault/src/notes.rs`) and the vault watcher's scan skips it (`SCAN_SKIP`) |
| Chat and model context | Nothing | Agents reach notes through the vault tools, which refuse `_data` |
| Backups | The ledger, inside the archive | `hq backup` seals the archive with a passphrase or key file (`docs/BACKUP.md`). Copies you make by hand are not covered |
| The review answer | Draft rows without names or messages | Owner's sign-in only, `Cache-Control: no-store` |
| Logs and command output | Counts only | `hq finance` prints numbers; `validate::Report` has no text fields |
| Repository fixtures | Redacted text | Allowlist redaction, random salt, one-time-code messages dropped (`src/redact.rs`) |

## What this does not protect against

- A phone or laptop that is unlocked, lost without disk encryption, or rooted.
- The vault is a folder of plain files. Anyone who can read your vault folder can read the ledger.
  Use full-disk encryption.
- The Suite's sheet APIs and the owner's signed-in web and phone apps read any vault path,
  including `_data`; that is how the ledger is shown. The boundary against agents is the vault
  tools, not the Suite. Review any new tool that takes a raw path before it ships.
- Deleting a ledger row does not remove it from earlier backups.

## Coming from Google Sheets

`hq suite import-workbook` brings an `.xlsx` download in as a native note on your machine, with no
network and no model. See `docs/finance/MIGRATING_FROM_GOOGLE_SHEETS.md`.

## Not built yet

- Capture on the phone (a share target or a file picker). Today you export from a computer.
- Airtel Money has few samples, so its parser is the least tested.
- Transfers between your own wallets, loan fee handling, and fees the message does not state:
  see `docs/techdebt/`.

## Not legal advice

This describes behaviour, not compliance. The plan notes a Uganda legal and privacy review before
any public pilot or any processing of other people's data.
