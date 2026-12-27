# State lines

Plain lines in a note that say where something stands. HQ reads them by rule when the section index
takes a note in. No model reads them, and no note is changed.

| Line | Means |
|------|-------|
| `Status: live (2026-12-26)` | How the thing the note is about stands |
| `Decision (Name, 2026-12-23): ...` | Something decided |
| `Open (Name): ...` | A question still open |
| `Closed (2026-12-24): ...` | Answers the open question it names, or else the last one above it |
| `Result of [[plan]]: failed, stopped (2026-12-23)` | How a plan in another note turned out |
| `Supersedes [[old note]]` | This note replaces that one (also the `supersedes` and `superseded_by` properties) |

A line may sit in a list or a quote, and its label may be bold. Lines inside code blocks are left
alone.

## Where they show

- `vault_state` lists `decisions`, `open` or `results`, by area and since a date. Open questions
  come oldest first with their age, beside the tasks that wait on the owner.
- A plan's results are shown with it on `vault_search`, `find`, `vault_read`, `vault_batch_read` and
  context packets.
- A replaced note is left out of search answers, which say how many were left out.
  `include_superseded: true` shows them. A read that names the note still works and says what
  replaced it.
- `vault_health` lists links in these lines that name no note, and notes that replace each other in
  a circle. Those are not held back.
- A save says so when the title or first `Status:` line disagrees with a later one.

## Who typed a decision

A decision counts as the owner's words only when the first kept version of the note that holds the
line came from the owner's own app. An agent that writes `Decision (Name, ...)` is shown as the one
who typed it. When old versions may have been dropped, nobody is named.

An outside agent is told nothing that a note marked `audience: private` says, a result on a public
plan included.

Limited keys (read, hand-off, notes and agent) are not given `vault_state`: the owner has not been
asked for that yet. HQ's own chat and full-access connections have it.

All of this starts once the section index has been built, on the charger.
