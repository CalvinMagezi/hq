# Background alignment without dreaming

Study, 2026-12-08. Asked by the owner after reading Google Research's SLEEP framework post. The question: HQ retired "dreaming" because it grew too complicated and made noise. Can something quieter keep HQ's notes, tasks and memories accurate and up to date, using only the harness, deterministic code and on-device models, and no billed model tokens?

Short answer: yes, but not by writing anything new. The retired design generated text about HQ's own knowledge and filed it as knowledge. The design here only reads, relates and marks. It never writes a note, never edits one, and the first and most useful piece needs no background job at all.

## 1. What SLEEP is, and what carries over

SLEEP (Google Research, arXiv 2606.03979) alternates two phases for a language model that must keep learning without forgetting.

| SLEEP idea | What it does to weights | What it means for HQ |
|---|---|---|
| Wake keeps new facts in fast, short-lived memory | Context and fast blocks hold new input | Chat, helper sessions, finish records, and the days since a note was last edited. These already exist and are cheap. |
| Consolidation adds capacity, it does not overwrite | New low-rank experts take the new knowledge so old parameters are untouched | **Overlay, never rewrite.** New information about a note lives beside the note (a mark, a link, a hint), keyed to the note's hash. The note file is never changed by a background pass. |
| Teacher is the frozen pre-update model | Compute the update, distil against the old state, then apply | **Propose, check against the untouched original, then apply with Undo.** Anything that would change a note's content is a card with the original kept (`note_prev`, reply Undo). |
| Prune the temporary store after consolidation | Reset the fast blocks once transferred | Hints expire. A mark disappears when the note's hash changes or the owner confirms it; hints older than a set time are dropped, not accumulated. |
| Consolidate abstractions, not raw data | Distillation compresses | Say "newer note exists" or "dates have passed", do not copy text into a second place. Copies are what turned the old memory insights into noise. |
| Dreaming: random cross-domain pairing, then a selection filter | MoE router activates unusual expert pairs, generates synthetic text, a gradient filter keeps the useful samples | **Dream over pairs, not prose.** Propose candidate relations between things that sit in different folders or topics, score them with cheap measures (shared names, dates, on-device embedding similarity), keep the few that clear a bar. Generating sentences is the part not to copy. |
| Reinforcement refinement from downstream results | Keep what improves the task | The owner's taps are the signal: confirm, dismiss, "still true". A kind of hint dismissed three times in a fortnight stops, the same back-off `now_suggestions` already uses. Adoption data stays on the device. |

What does not carry over: SLEEP changes model weights. HQ has no weights to train and should not grow any. The point of the paper that does apply is the shape, not the mechanism: two timescales, add without overwriting, check against the frozen original, forget what is spent.

## 2. Why dreaming was retired, from the record

Sources: `docs/plans/simple-hq.md`, `crates/hq-db/sql/052_purge_cognition_memories.sql`, `docs/techdebt/memory-consolidation-no-local-route.md`, `CHANGELOG.md` (the nap, dream and deep sleep entries), PR 807, PR 922, and a read-only look at the owner's live vault on 2026-12-08.

1. **It made knowledge out of its own output.** The cognition layer wrote model-generated memories. On the owner's server they were 87% of all memories, mostly at the decay floor (migration 052 deletes them). The consolidator wrote `Notebooks/Memories/<time>-insight.md` notes. The live vault still holds 92 of them (10% of 889 notes) from 2026-09-17 to 2026-10-15. They restate chat memories, including private matters, and make status claims ("the sweep is still at review") that were wrong within weeks. One carries a hand-written "Superseded 2026-11-01" banner at the very bottom because nothing else could correct it. Nothing marks the rest as generated.
2. **A model on a timer.** A nap watcher, a dream cycle and a 2 a.m. deep sleep ran whether or not anyone needed them. The simple-hq plan names the rule that replaced it: no model on a timer.
3. **Notes left the device.** The `dream` alias routes to Cerebras, Groq, OpenRouter, OpenAI and DeepSeek. Consolidation became opt-in in PR 807, and no local-only route exists.
4. **Nobody consumed the output.** The techdebt note says it plainly: nothing else in HQ needs the summaries.
5. **No cap, no measure.** Nine inbox producers had no shared cap until PR 922. The prompts were written against a 70B model.

The rule for this round, from that list: **align by annotating and relating. Do not mint new notes or memories. Do not run a model on a timer. Do not send anything off the device. Do not add a producer without a cap and a count.**

## 3. What HQ already has

| Piece | Where | Use here |
|---|---|---|
| Note index with path, folder, mtime, hash | `hq-db` `note_index` (182) | cheap listing and series lookups |
| Who wrote each version, and review state including `superseded` | `hq-db::provenance`, `note_marks` | owner-written notes count as trusted, agent-written stay untrusted; review state changes only through `note_review`, so background code must not touch it |
| Freshness classes in context packets | `hq-memory::context_packet::classify` | reads only properties and age; never saw a banner or a series |
| On-device vectors for notes and memories | `hq-memory::local_embed`, `hq_db::search::find_similar_notes`, `memory_embeddings` | similarity without a generative model; only when the model is already on the machine |
| Topics, tidy log, caps, away gate, Undo | `hq_db::topics`, `topic_tidy_log` (192), `topic_idle` | the template for any background pass: away-gated, capped per day, one notice, Undo |
| Typed task links and finish records | `task_links` (83), `task_checkpoints` (84), PR 1099 | the evidence for "this task was done around"; task verification already reads it |
| Task verification sweeps | `docs/TASK_VERIFICATION.md` | its "Nothing to check" group is exactly the old finished-in-effect tasks |
| Nudge cap and inbox sources | `value_items::emit`, PR 922 | any new line goes through it |
| Scorecard | `hq scorecard` | where a count belongs |
| Vault health and filing advice | `hq vault health`, PRs 1057, 1060 | already advice-only; the same posture |

## 4. What the live vault shows

Read-only, 2026-12-08, 889 notes.

* Most notes have no front matter at all, or only tags. The properties the context packet reads (`status`, `superseded_by`, `valid_through`) almost never exist, so freshness there mostly meant "edited recently or not".
* The vault already has a convention for staleness: a `> **Superseded <date>:** ...` banner written at the bottom of a note by hand. HQ's reading tools returned it as ordinary text, and a reader that stops early never saw it.
* Many notes are dated snapshots by name: status boards, "where we stand", audits, handoffs. Several are series (`orphans-2026-11-01` through `orphans-2026-12-05`, five audits of the same wiki). A newer one makes the older ones history.
* Plans carry their own dates ("next data read 2026-11-01", "keep a widget with sales by 2026-11-27"). Once those days pass, the note is describing a past future.
* Imported meeting notes say "auto-generated, may contain errors" in their first lines. A reader should hear that.
* A file's modified time can lie low: adding a banner moves it to the day the banner was added, not the day the content was true. The date in the name is a better "as of" than the file time.

## 5. The design

Three layers, none of which writes knowledge.

**Capture** already exists: chat, the note index, finish records, topic work.

**Relate** works out how things stand to each other, deterministically where it can, with on-device vectors where it cannot:

* a note to its own words ("superseded" banner, "auto-generated", dates that have passed);
* a note to its siblings (same name, later date);
* a note to other notes (very similar and newer, later);
* a task to other tasks and to finished work (links, finish records, merged pull requests, later).

**Surface** puts the result where HQ is already looking, at the moment it matters:

* on the note itself when HQ reads it (a `freshness` field with one plain sentence);
* on a task when HQ reads it (later);
* in the Now strip, the weekly review line and the scorecard as counts (later, under the nudge cap).

Compute tiers, with what leaves the device:

| Tier | What | Leaves the device |
|---|---|---|
| T0 | Rules over names, dates, text, SQL | nothing |
| T1 | On-device embedding model (already used for search), only when already installed | nothing |
| T2 | A local generative model (Ollama) to rank or explain candidates, never to write | nothing, but only if a local-only fence exists first |
| T3 | A harness lane session reading notes | notes go to the vendor of that lane; not proposed |

## 6. Ranked plan

1. **Read-time freshness marks** (T0, built in this change). No job, no table, no cap needed because there is nothing running. `hq_memory::note_freshness::assess` is called by `vault_read`, `vault_batch_read`, `vault_search` (name and date reasons only, a hit has no text) and by context packets (a banner now makes an entry `historical`). It returns nothing for an ordinary note. For others it adds `freshness: {says, flags, age_days}`. Reasons: superseded property or banner, auto-generated or model insight note, dated name a month back, dates after the last edit that have passed, a newer note of the same series, not edited for 120 days. `hq vault freshness` is the dry run: counts and examples, nothing written.
2. **Task relation hints** (T0 first). For an open task, find other tasks in the same initiative with nearly the same title that are complete or archived, and tasks and finish records that link a pull request or commit whose label shares the task's distinctive words and was made after the task. Show them on `task_get` and `task_next` as "possible duplicate of" and "possibly done by". Feed the same list into the sweep's "Nothing to check" group as the link to offer. Never changes a status. The 811 tasks waiting in review are the first audience.
3. **Git facts for tasks without links** (T0). A read-only host look (`git log` since the task's date, subject lines only) for repositories the initiative uses, through the existing no-card host probes. Same matcher as item 2.
4. **Candidate relations between notes** (T1). A table of `(note, other note, kind, score, both hashes)` filled by an away-gated pass under a daily cap and a count in the scorecard: newer and very similar, near duplicate, cross-folder neighbour. Valid only while both hashes hold. Surfaces in the same `freshness` sentence. The pass runs only when the vector model is already on the machine.
5. **Owner actions on a mark** (no model). "Still true" records a hash-keyed confirmation and silences the age and dated reasons until the note changes. "Superseded by X" and "archive the older ones" are cards with Undo, using `vault_move` and `note_prev`. Anything that changes a note's text is a card; an overlay mark is not.
6. **Feedback loop.** Confirm and dismiss counts per kind, on the device, feed the same back-off as `now_suggestions`.
7. **Memories.** Near-identical saved memories already fold on repeat. A newer similar memory could win recall over an older one. Contradictions need a model, so they wait.
8. **Not recommended:** a local route for the retired consolidation task (it writes new text, which is the failure above; delete it once item 4 proves out), a harness session that reads the vault, any pass that edits a note on its own.

## 7. Failure modes and guards

| Failure | Guard |
|---|---|
| Marks say "check" on a note that is fine | Wording is "check before relying", not "wrong". Marks are silent for ordinary notes. Journal-style names (digest, log, meeting, insight, daily) never count as a series, so old entries are not called replaced. `hq vault freshness` lists examples so the rules can be tuned on the real vault before anyone trusts them. |
| A banner or note text steers the model | The sentence never copies the note's words, only the kind of reason, a date, and a note name stripped to plain characters. |
| File times reset by a restore or sync | Lapsed-date detection only fires for dates after the file time, so a reset hides reasons instead of inventing them. The date in the name is used as the "as of". |
| Old marks outlive the note | Nothing is stored in this piece. For stored hints (items 4, 5): keyed to the content hash, dropped when it changes, dropped after 30 days. |
| Background noise | Items 4 and 6 run only when the owner is away, under a daily cap, with failed attempts counted, and surface through the existing nudge cap. Item 1 has no background work. |
| A mark changes what is trusted | Review state is not touched. Provenance and `note_review` stay the only way trust changes. Agent-written notes stay untrusted whatever their freshness. |
| Corruption | No code in this plan writes a note. Item 5 writes only on an owner tap, with the original kept and Undo. |
| Cost | T0 and T1 only. Nothing calls a billed provider. |

## 8. How we will know it works

* `hq vault freshness` before and after: counts by kind on the real vault, read by the owner once.
* Unit tests use the shapes found in the real vault (banner at the bottom, dated status note, orphans series, auto-generated meeting import, the insight notes).
* Scorecard line (next): notes flagged, marks the owner confirmed or dismissed. Marks dismissed more than they are confirmed are a bug in a rule, and the rule is removed.
* A labelled sample for item 2: a set of old tasks with a known "done around" answer, scored like `extraction_eval.rs`, before it shows anything to the owner.

## 9. What was built with this study

* Item 1 (PR 1103, merged): `crates/hq-memory/src/note_freshness.rs`, the read hooks in `hq-tools`, `hq vault freshness`.
* Item 2, first slice (follow-up PR): `crates/hq-db/src/tasks/related.rs`. `task_get` adds `related_work` for an open task: same-initiative tasks with nearly the same title, and PRs or commits other tasks linked after this task was created that cover most of its words. Strict thresholds (two shared words and 60%), one line per other task, omitted for tasks-scope callers. Not yet wired into the sweep's no-artifact group, no git facts, no labelled sample yet.
* Items 3 onward are not built.

## 10. Decisions for the owner

1. Is the one-sentence `freshness` field on note reads welcome as it stands, or should it appear only on notes HQ is about to quote?
2. Item 2 first or item 4 first? Item 2 serves the 811-task backlog; item 4 serves the vault. Recommend 2.
3. Delete the retired consolidation task and the `dream` alias once item 4 works, rather than giving it a local route? Recommend yes.
4. Should the insight notes from September and October be moved to an archive folder by a card, after a read of a few? They are the clearest residue of the old design.
