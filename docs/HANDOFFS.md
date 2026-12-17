---
audience: owner
order: 87
summary: "How HQ leaves finished work that is not code for one tap, and what it noted it assumed."
updated: 2026-12-15
---

# Handoffs: finished work, one decision

HQ gets a code change to you through a branch and a pull request: it can try things freely in the
branch, and you decide once. A handoff is the same two steps for everything else. HQ builds the
thing in a staging place, writes down the choices it made without asking you, and leaves one item
in your Inbox. Nothing outside HQ changes until you tap.

## What you see

An item in Needs you with the title, a short summary, the **Assumptions made** and one sentence
saying what Approve does. The same assumptions sit at the top of the note itself, so they travel
with it:

```
> **Assumptions made**
> - Used UGX throughout
> - Left out Airtel Money, which the export did not include
```

Correcting one assumption is faster than answering five questions in the middle of a job, which is
why HQ does not ask them. If one is wrong, say so in the chat and HQ stages a new version; the old
card goes away.

## Approve, Reject, Dismiss

- **Approve** does what the card says: files the staged note where it was made to go, or replaces
  the note it was made to update (the old one goes to the trash and can be restored). If the target
  appeared in the meantime nothing is overwritten and the item stays open.
- **Reject** drops the handoff. The staged note stays where it is.
- **Dismiss** is "not now". The handoff stays staged and is still listed at `GET /api/handoffs`.

A second tap, from this phone or another device, finds nothing left to do.

## What HQ may and may not do

- The `handoff` tool only stages, lists and withdraws. It cannot apply: only your tap does, through
  the owner's answer route. A test fails if a tool, the agent or the MCP gateway names it.
- A note must be under `Notebooks/` and a plain markdown path; HQ's own folders, hidden folders and
  paths that climb out are refused. HQ never overwrites an existing note without `replace`, and
  replace only after you approve.
- At most 20 handoffs wait at once. Staging under the same key replaces the older version.
- If HQ had read outside text (a web page, an email, a document) when it staged the work, the card
  says so first.
- The item is shown on your own devices and never pushed, because a title or a draft should not
  cross a push service. It is a proposal, so the daily nudge cap never holds it back.

## Where it lives

| What | Path |
|------|------|
| Kinds, limits, the assumptions block | `crates/hq-core/src/handoff.rs` |
| The table | `crates/hq-db/sql/214_handoffs.sql`, `crates/hq-db/src/handoffs.rs` |
| The tool, and what a tap does | `crates/hq-tools/src/handoff/` |
| Approve and Reject on the item, the list | `crates/hq-web/src/handoff_api.rs` |

## Filing several at once

When two or more finished pieces of work wait, the web Inbox shows a card above the requests with one
button, "File all N" (`POST /api/handoffs/file-safe`). It goes through the same path as each item's own
Approve: the note is filed, then the item is answered. It only takes handoffs that add a new note and were
staged by a session that read no outside text. A handoff that replaces a note, or came from a session that
read outside text, is skipped and keeps waiting for its own look (the answer counts them as
`left_for_you`). The Needs-you list stays the one place decisions live; this is a button on it, not a
second surface.

## Email: a draft, never a send

`handoff stage kind=email` takes `to`, optional `cc`, `subject` and `body` (no Bcc, no attachments).
Addresses must be plain `name@host.tld` (anything that could add a recipient or a header line is
refused), at most 10 each. The card shows every recipient, the subject and the whole body, then the
assumptions, then "Approve saves this as a draft in your Gmail. HQ does not send it."

Approve builds the message from the checked payload and runs one fixed `gws gmail users drafts create`
call on the machine HQ runs on. HQ has no send path: the owner reads the draft in Gmail and presses
Send there. If `gws` is missing or not signed in the tap fails with the reason and the handoff stays
staged to try again. An email is never filed by "File all". Not run against a live Gmail yet: the
first real draft is the check.
