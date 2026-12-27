# The brief

`brief(about, since?, reader?, budget?)` is the first thing an agent asks of the vault. It is built
by rule from the section index (`section-search.md`), the state lines (`state-lines.md`) and the
change list. No model is called and no note is changed.

## What it answers

`parts` is a list, in this order: where it stands, decisions, changes, open questions, sections.

| Key | Holds |
|------|-------|
| `stands` | Each note's first `Status:` line, and results of plans |
| `decisions` | `Decision` lines, newest first, with who typed them |
| `changed` | The latest change of each note it draws on, then of others in their areas |
| `open` | `Open` lines not yet closed, oldest first |
| `sections` | The best section of each note, with its heading and line range |
| `match` | For each question asked (split at `?`, `;` and new lines): `strong`, `weak` or `none` |
| `held_back` | Private notes and replaced notes left out, and what did not fit |
| `receipt` | An id for the exact versions used |

The default is about 6,000 characters. `brief_check(receipt)` names the sources that changed or are
gone. The last 500 receipts are kept (`brief_receipts`).

`changed` starts at `since` (a day), else where `reader` last confirmed the change list, else a week
ago. A brief never moves that place.

## Private notes

An outside caller, or a question that reads like writing for someone outside, is told nothing a
private note says. The count of what was left out is given.

## Hub notes

A note whose name ends `-Hub`, or that is tagged `hub`, is read with a `live` part on its first
page: the area's status, its last five changes and its open questions. HQ works it out on the spot.
It is not saved and is not part of the note's `content_hash`.

## Who has it

HQ's own chat, full-access connections and the limited keys that read notes (read, hand-off, notes
and agent), as the owner chose on 27 December 2026. A read-only connection is told on connect to
start with `brief`.
