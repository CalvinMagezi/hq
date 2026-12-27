---
audience: owner
order: 70
summary: "Pin notes so HQ always has them in mind."
updated: 2026-12-27
---

# Pinned notes

A note is pinned when its frontmatter has `pinned: true` (or `yes`). The words
anywhere else in the file, in the body, a quoted mail or a code block, do not
pin it. The web app's Vault home shows a row of four pins and "All N pinned", which opens a
page of every pin (up to 50) grouped by top project folder, with Unpin. Up to 10 pins are loaded
into the context of every HQ chat turn, wrapped as vault data
(`hq_vault::system::get_system_context_keeping`, the context engine's
injection layer). A pin is therefore a standing note to HQ itself, which is why
who pinned it matters.

## Who pinned it

The rule lives in `hq_db::provenance::pin_suggested_by`: a pin on a version of a
note that an agent wrote (provenance `agent` or `generated`) and the owner has not
accepted is a **suggestion**.

- A suggestion shows in the web app's pinned list with the name of the agent
  that pinned it and a "Keep pin" button. It is not loaded into HQ's context.
- The owner keeping a pin (the button, or pinning the note in the app) records
  an owner write and accepts the version on disk (`review_note` with
  `accepted`), so the pin is trusted from then on.
- An agent editing a pinned note later writes a new version that nobody has
  accepted, so the pin is a suggestion again until the owner keeps it.
- `reviewed` does not count: agents may set it on each other's work.
- A version nobody recorded (edited outside HQ's tools, or pinned before this
  rule) stays trusted, unless the last version anyone did record is an agent's
  that the owner has not accepted: changing the bytes does not make it theirs.
  The other exception is under `Notebooks/Memories/`. Only HQ's memory
  consolidator writes there, from text it read and summarised, so a pin on a
  version nobody recorded, or one recorded as a system write, is a suggestion
  until the owner keeps it.

## Pinning from an agent

`vault_pin` (`{path, pin}`, `pin` defaults to true) sets or clears `pinned`
without touching the body. Every call is recorded as an agent's write, an
unattributed caller included, so a pin made through the tool is always a
suggestion. An agent may unpin its own suggestions but not the owner's pins.
Pinning a note in a system folder through a claude.ai connector waits for the
owner's approval, like any other write there.

## A pin HQ writes for the owner

`_system/STANDING_RULES.md` holds the standing rules the owner kept (`docs/STANDING_RULES.md`). It is
written when the owner presses Keep on the Memory card, recorded as the owner's write, so it is a
trusted pin from the first line. It has a place of its own among the pins HQ reads (below). The
Memory card says so if HQ is not reading it, which now means its pin was taken off or is not the
owner's.

## Which pins HQ reads

HQ loads at most 10 pins into a chat (`hq_vault::system::PINNED_CAP`), listed by one function,
`hq_vault::system::get_pinned_notes_report`. `_system/PREFERENCES.md` and
`_system/STANDING_RULES.md` come first and keep their places. The rest come from `Notebooks`,
`_system`, `_plans` and `_moc` in that order and in name order inside each. With more than 10 pins,
which ones depends on that order, not on recency, so the apps ask the same function instead of
guessing.

A chat turn does not walk `Notebooks`: the note index names its pinned notes, and only those files
are read, each still having to pin itself. Until the index has finished a first pass the folder is
walked. `_system`, `_plans` and `_moc` are small, are not indexed, and are walked.

A pin longer than 1,500 tokens is cut at a line end, with a line saying how much was left out and
the `vault_read` call that reads on. `hq_db::provenance::pin_is_trusted`
is the owner filter both the prompt and the apps pass to it, so a suggested pin is never read.

`GET /api/pinned` (additive; a client that does not know the fields ignores them):

```json
{
  "notes": [{ "path": "...", "title": "...", "suggestedBy": null, "hqReads": true }],
  "hqReads": [{ "path": "Notebooks/Projects/x/a.md", "title": "A", "listed": true },
              { "path": "_plans/p.md", "title": "A plan", "listed": false }],
  "hqReadsCap": 10
}
```

- `notes[].hqReads`: HQ loads this pin. A client draws the "HQ reads" mark from it.
- `hqReads`: every pin HQ loads, in loading order. `listed` is false for a pin in HQ's own folders
  that `notes` does not carry (a plan or a map of content); the web All pins page lists those under
  "HQ also reads". HQ Lite leaves out anything outside `Notebooks`.
- `hqReadsCap`: the most HQ ever loads.

The walk reads the pinned notes it finds, so the call costs about what building a chat's context
costs. The tests in `crates/hq-web/src/vault_api/tests.rs`
fail if the marks and the prompt's pinned notes ever differ.
