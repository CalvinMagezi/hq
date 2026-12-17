# Parts, fan-out and picture slots

Several writers can fill one document, deck or sheet at the same time without colliding. This page is
what each piece does and what it does not.

## Parts

A **part** is a run of blocks found by name, not by position (`crates/suite/hq-suite-adapter/src/parts.rs`).

| Note | Parts | Key |
|------|-------|-----|
| doc | the text before the first `## `, then each `## ` section with everything under it | `intro`, `section:Budget` |
| slides | each card | `card:Q3 results` |
| sheet | each named sheet block | `sheet:Stock` |
| dashboard | each tile or plot that has an `id=` | `block:rev-by-month` |

Two parts with one title get `(2)`, `(3)`. Nothing is added to the note, so every note has parts.

`office_edit` actions: `parts` (a line per part: key, `hash`, `state` empty, drafting or filled, size),
`part` (one part's text and hash), `replace_part` (`part`, `hash`, `markdown`). A section or card keeps its
heading and its key; the new text may not carry a `## ` heading of its own or change a sheet's name or an
id, because that would change the set of parts. A write quotes the hash it read, so a part changed since is
refused and nothing is written. Other parts being inserted, deleted or rewritten does not make it stale.

## Fan-out: `office_part`

HQ opens a note with `plan` (a style brief of at most 800 characters) and gets a short `helper_brief` for
each helper's prompt. A helper `claim`s one part, `write`s it and says `done`. It sees that part and the
style brief, never the rest of the note, and may touch only a note HQ opened. State is one JSON file per
note in `_data/office-parts/`. A lease lasts 30 minutes and every call renews it, so a helper that died
frees its part. HQ's own edits are never blocked by a lease; if HQ changes a part a helper holds, the
helper's write is refused ("changed since you read it") and it reads again. The replaced text is kept for
Undo like any other `office_*` write, and the note's history names the helper.

HQ-only actions (`plan`, `assign`, `status`, `release`, `close`) are refused when the call carries a helper
session; helper actions (`claim`, `read`, `write`, `done`) are refused to HQ. The session proof is the
gateway's `_hq_caller_session`, which a model cannot set.

## Picture slots

A slot is an ordinary markdown picture whose file is not in the vault yet:
`![Women sorting matooke at a market stall](Assets/market.png)`. The alt text is the brief and the
accessibility text; the path (from the note's folder) is where the file lands. Every writer already turns a
picture it cannot find into its alt text, so a slot that never fills still exports. `office_edit` action
`slots` lists the pictures and which are in place. `office_check` names a picture with no alt text, a
picture that never arrived and a section with a heading and nothing under it.

## Pictures from a helper that can make images

A helper with image generation (Codex and Antigravity are the two HQ knows of) makes each picture of its part
as a png or jpg file in its own working folder, then calls `office_part picture` with the `slot` (as listed in
`pictures_needed`) and the `file`. HQ asks the host that runs the helper for that one file (`agent.image`:
inside the helper's folder only, a real png, jpeg or webp by its first bytes, at most 8 MB), decodes it, scales
it to at most 2400 pixels on the long edge, and writes it where the slot points, as the format the slot's
name asks for (`.png` or `.jpg`). The helper never carries bytes through a tool call. A helper may fill only
the slots of the part it holds, and only one that is still empty. HQ does not wait for pictures: the rest of
the document is finished and checked, and a slot that has not arrived is named by `office_check`.

What is and is not known about the helpers: see `docs/techdebt/office-helper-images-unverified.md`.
