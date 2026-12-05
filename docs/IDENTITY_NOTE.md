---
audience: owner
order: 83
summary: "What HQ believes it is, can do, is doing and has learned, in one note you can read, with its history."
updated: 2026-12-05
---

# The identity note

`_system/IDENTITY.md` is the one place the owner reads what HQ believes it is. It is for reading, so
it is **not** added to any prompt and costs no tokens per turn. What a session runs on is still
`_system/SOUL.md`.

| Section | Who writes it |
|---|---|
| What I am | the owner |
| What I can do | code, from `crates/hq-tools/assets/capabilities.yaml` resolved against this install |
| What I'm doing now | code: counts of open tasks by status, never a title |
| What I've learned | HQ, through `identity_note` `learn`, one plain sentence at a time (newest 25 stay) |
| What I intend | the owner |
| Recent changes | code, from the history |

`SOUL.md` (values and boundaries) is only ever changed by the owner or by `hq install --upgrade`
(which keeps a backup).

## Showing it

Both files are marked `pinned: true` and `GET /api/pinned` lists them on the full profile
(`PINNED_SYSTEM_NOTES` in `crates/hq-web/src/vault_api.rs`), so the Notes home on web and phone shows
them with no client change. HQ Lite never serves `_system`. Unpinning removes one from the list.

## History

Before any change by the owner or HQ, the text on disk is kept in `_system/history/identity/`
(`<UTC time>-<owner|hq|auto>.md`), so an edit made in the Notes app is kept too, then the new text.
The refresh of the generated sections does not count as a change. The newest 120 are kept.

## What keeps outside text out

- `identity_note learn` is refused by `governance::tainted_calls::identity_refusal` once a session has
  read outside text, and on any turn nobody typed. Not an approval card: code decides.
- A helper or an outside caller (`_hq_caller_session`, `_hq_connector`) is refused in the tool.
- A line must be one plain sentence: no address, markup, code or long token (`learned_refusal`).
- The generated sections are fixed capability wording and numbers.

## Weekly digest

The daemon task `identity-note` (6 hours, `daemon.identity_note`) refreshes the generated sections and
puts one device-only inbox item a week saying what changed. No model is used.
