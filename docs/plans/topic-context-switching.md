# Topic context switching: a harness-side router and a small context card

Status (2026-12-05): approved by the owner, being built in the order of section 10. PR 1 (index in the turn note) is done.

Study, 2026-12-05. Nothing is built. Read against `main` at 9afcc8d (#950). Companion docs: `docs/TOPICS_CONTRACT.md`, the Topics spec (`topics/Topics-Design-and-Build-Spec-2026-12-04.md`), and the Vault spec V3 (`Notebooks/Projects/Agent-HQ/Vault-Navigation-and-Topics-Build-Spec-2026-12-05.md`).

## 0. The short version

The owner's ask: while the owner talks, the harness (not the model) works out which subject they are on, and puts a small block in front of HQ with links to the right notes, tasks and earlier messages. They can jump to something else and come back, and the connections feed the graph.

What I found in the code, in order of importance:

1. **There is already a place for this, and it is the right place.** Each turn builds a "turn note" that goes just before the owner's message (`session/loop.rs`, `TURN_CONTEXT_HEADER`). The LLM layer puts its cache breakpoint on the message *before* that note (`hq-llm` `block_before_turn_context`). So the note is, by design, the region that may change every turn without hurting the cache. Memory recall, the owner's clock and the host line already live there. The topic card belongs there too.
2. **The topic index is in the wrong place.** Today it is appended to the end of *history*, before the note (`fold/topic_index.rs`, called from `history_from`). That keeps it out of the system prompt, which is good, but it sits between the last history message and the cache breakpoint. On providers that need an explicit breakpoint (Anthropic, Claude via OpenRouter) the breakpoint lands on the index message, and the next turn's request puts two new messages where the index was, so the cached history is not a prefix any more. Providers that cache by plain prefix (Gemini, OpenAI style) are not hurt. I reasoned this from the code and did not measure it; section 7 has the test that settles it. The fix is free: render the index inside the note.
3. **Nothing decides "which topic is this message about" at turn time today.** A message gets a topic only if it was sent from inside a topic, was a swipe-reply to a filed message, or is a helper post stamped with a work id. Everything else is "loose" and is sorted later, in batches, by the opt-in classifier (`topics.classify`, default off), which needs a model call and runs after the fact. So the model sees the flat chat plus a list of names and has to choose to call `topic_read`. That is the "depends on the LLM" part the owner wants gone.
4. **The heavy lifting can be done with parts already on the device.** A 256-dimension-class static embedding model (Model2Vec, `potion-base-8M`) is already used for memory recall, at well under a millisecond per text on a budget phone, with a 60 ms budget and a plain-words fallback. Chat search has FTS5. Topics have names, one-line summaries, tasks (via initiatives) and, soon, notes (V3). A router that scores a message against those needs no model call.
5. **Be honest about what this saves.** The topic card is a few hundred tokens against an average 52,000-token chat call. It will not move the token bill by itself. Its value is in avoided round trips (each avoided "let me search for where we were" is one more 50k-token call) and in not losing the thread after a switch. So the success measure is **model calls and searches per owner message, plus recall after a switch**, not "tokens in the card".

Recommended first slice: **PR 1, move the topic index into the turn note** (small, fixes a likely cache leak, prerequisite for everything else), then **PR 2, the router in shadow mode** (logs what it would have chosen, injects nothing, so we get real accuracy numbers from the owner's own use before any card reaches a model).

Decisions only the owner can make are in section 9.

## 1. Current state

### 1.1 How a turn's context is built today

Per owner message the web (and the relays, through `run_native_hq`) builds a fresh session. The request is, front to back:

| Part | Where it comes from | Changes how often |
|---|---|---|
| Tool schemas | registry (about 24 KB on the phone) | when tools load |
| System prompt | soul, user model, identity, harness block, pinned notes (about 17.7 KB) | rarely, but see the cache-drop note: the front changed between typed and helper-driven turns until #906 |
| History: fold blocks, then the tail | `fold::history_from`; tail target 6,000 tokens or 16 messages, folds at twice that; blocks budget 6,000 tokens | grows at the end by two messages a turn |
| **Topic index** (Topics on, main chat only) | `topic_index::append`, one user-role message | when topics or their lines change |
| **Turn note** | memory recall, owner clock, host line, withheld-tools line, tool hint, deferred catalogue | every turn |
| The owner's message | | |

Then the tool loop appends assistant and tool messages for the rest of the turn (median 9 model calls per owner message, p90 32, from the Dec 3 snapshot).

Three facts that shape the design:

* **Topics do not change what the model sees.** `filing.rs` says it outright: a topic changes where a message is filed, never what the model sees. History stays flat, with global fold blocks cut by date that mix subjects (spec 8.3 already says they cannot serve a topic). Spec 8.2 says not to give a topic view its own history prefix. This study keeps that rule.
* **The cache breakpoint is placed relative to the note.** `anthropic/wire.rs` and `openai_compat/mod.rs` mark the block before the newest note, plus the last tool and an automatic end-of-request breakpoint. The tests in `fold_recall.rs` assert a string-prefix property for the index; they do not run the wire builders, so they cannot see the breakpoint effect in point 2 of section 0.
* **A message is never embedded.** Only fold summaries and memories are. The single-chat-search plan decided that embedding every chat message on a phone costs more than it finds. This design agrees and embeds only the incoming message (once, in memory) and a small signature per topic.

### 1.2 What the topic index costs

Code: `hq_db::topics::index` caps it at 12 open topics, names to 60 characters, lines to 100, sorted by tag so the bytes are stable. Heading is 143 characters (about 36 tokens). A realistic entry such as `- Shop website for a client (#shop-website): waiting on the client's reply about the hosting quote` is 98 characters, about 25 tokens. So:

* typical, 5 topics with lines: about 36 + 5 x 25 = **160 tokens**
* full, 12 topics with lines: about 36 + 12 x 30 = **400 tokens**, 0.8% of an average call

The spec's own target is 30 tokens per entry and the test holds each line to 40. These are character-count estimates (4 characters a token), not provider counts.

### 1.3 What the classifier does and what it costs

`fold/topic_classify.rs`, off by default. After the owner has been away and seen the messages, it takes up to a batch of loose messages (at least 8, each cut to 120 tokens, about 1,000 to 3,000 tokens in) plus the topic list, makes one call on the `context_fold.model` alias (`bulk`), and files only lines at confidence 0.85 or more. At most one "fold this subject?" offer a day, only for 6+ messages. Hostile text cannot choose a tag that was not offered, and outside questions and tainted replies are never sent. It is a good safety design, and it is the wrong tool for the card: it is batch, late, needs the provider, and only files what it is surest of.

### 1.4 What is measured and what is not

Measured (live ledger via `budget_status`, last 3 days, counts only):

| | Chat origin |
|---|---|
| Calls | 692 |
| Average input per call | 52,067 tokens |
| Cache share | 70.0% (86% on the retired install) |
| Cost | $0.18 for 3 days (most calls are on zero-cost models) |
| Local embedding calls | 4,747 (free, on device) |

Not measured, and why it matters here:

* **Real main-chat numbers** (chatter share, per-message call counts). The main chat lives on the phone; the Mac copy is a Dec 3 snapshot with 2 messages in it (`topics-measures`).
* **The real-model recall run** (`cargo test -p hq-agent --test topic_recall -- --ignored`) has never been run. It needs a provider on the owner's Mac.
* **How the 52k splits.** From config I estimate system plus tools at about 10,000 tokens (41.7 KB), history at 6,000 to 18,000, and the rest, often 40% or more, is tool results and growth inside the loop. That is an estimate from constants, not a trace. A counts-only section log per call (system, tools, history, index, note, loop growth) is cheap and should be the first measurement.
* **Whether Topics is switched on on the phone.** `config_edit get topics.enabled` is not an exposed key, so I could not read it. If it is off, the 70% number has no index in it and the cache finding in section 0 is a prediction for when it is switched on.
* **Router latency.** No router exists. Estimates are in section 2.4 and are labelled as such.

## 2. The router: which topic is this message about

A pure function in the harness: input is the owner's message and a little state; output is a ranked list with a confidence band. No model call in the default path.

### 2.1 Signals, cheapest and most certain first

| # | Signal | Cost | Strength |
|---|---|---|---|
| 1 | **Explicit**: the send frame's `topic` (composer inside a topic), a swipe reply to a filed message, a `#tag` or an exact topic name in the text, a vault path or `hq://` link in the text that is bound to a topic (V3) | microseconds | certain |
| 2 | **Entities**: names in the text that exist in `entity_nodes` (lookup only, never create), mapped to topics through a new `topic_entities` count | about 1 ms | strong |
| 3 | **Lexical**: BM25 over a tiny FTS table of topic signatures (name, line, summary head, task titles, bound note titles). Fifty rows, so microseconds | under 1 ms | medium |
| 4 | **Meaning**: local embedding of the message against each topic's signature vector | 1 to 5 ms with the model loaded | medium; the only signal for paraphrase |
| 5 | **Carry-over**: the topic the previous owner message was routed to, decayed by the gap (about a 20-minute half-life) | free | strong for short follow-ups |
| 6 | **Work bindings**: a running helper, a task in progress, or a question HQ just asked in topic T makes T likelier for "do that", "yes", "the second one" | one indexed read | medium |

Scoring is a fixed weighted sum with hand-set weights and thresholds, not learned. Thresholds are tuned on the shadow log (section 7), not guessed.

A short or deictic message ("ok", "and the price?", "do the second one") scores almost nothing lexically, so it takes carry-over and work bindings. A long message with its own anchors can beat carry-over. Switching away from the current focus needs a margin over carry-over, or two weak messages in a row, so one stray question does not flip the card.

### 2.2 Output and bands

```
Focus { primary: Option<TopicId>, secondary: Option<TopicId>,
        band: Certain | Confident | Maybe | None,
        switched_from: Option<TopicId>, gap_minutes: u32, why: signal bitmap }
```

* `Certain` and `Confident`: a card is built.
* `Maybe`: a one-line card naming the two best candidates as a guess ("could be #fees or #website"), no resume packet.
* `None`: no card. This is the **safe failure**: HQ behaves exactly as today, with the flat history and the index. A wrong or missing route can never remove context, only fail to add a pointer.

A second topic is reported when its score is at least 80% of the first (a message like "use the fees budget for the website").

### 2.3 Where it runs and what it stores

* Runs once per owner message, after the message is saved and filed (so it knows the message id, the explicit topic and `reply_to`), before the session is built. One call site per history builder: `ws/mod.rs` (new module, a few lines in the 2,139-line file) and `hq-relay/src/main_chat.rs`, next to the existing `history_from` call.
* Never runs for: off-the-record messages, Private chats, guests, MCP callers' questions, helper turns. The same gate `learns_from_turn` uses for memory recall.
* State: `topic_focus(thread_id, topic_id, since, last_message_id)` (one row), `topic_vectors(topic_id, model, sig_hash, vector)`, a signature FTS table, and `topic_route_log` (section 7). All derived, device-only, rebuildable. An edit or regenerate that deletes messages restores focus from the log.
* It does **not** file the message. Filing changes what the owner sees (cards, auto-fold), so it stays with the owner, the composer and the classifier. Optional later: high-confidence routes file with source `classifier` behind a setting (option H).

### 2.4 Cost and latency (estimates, not measurements)

| Step | Estimate on a budget phone | Basis |
|---|---|---|
| Embed the message | 1 to 5 ms | `local_embed.rs`: "well under a millisecond per note", plus tokenizer |
| Cosine over 12 to 50 signatures | under 0.1 ms | 256 floats each |
| Signature FTS | under 1 ms | table of tens of rows |
| Entity lookup, carry-over, bindings | 2 to 5 ms | indexed reads |
| **Total, p50** | **about 10 ms** | |
| **Total, p95** | **under 40 ms** | |
| Hard budget | **60 ms, then no card** | recall uses 150 ms with a 60 ms embed budget |

Memory: signatures are one vector per topic, a few KB total. No per-message vectors are stored. The model is already resident for memory recall (about 36 MB); if it is not on the device the router runs on lexical and explicit signals only.

A model call on low confidence (the "cheap model" in the brief) would add roughly 0.4 to 1.5 s before the main call and send the message and topic names to the `context_fold.model` provider, which is the privacy cost the owner set a rule against. In money it is negligible (about 1,000 input tokens). I recommend **not** putting it in the hot path (option G). Low confidence already degrades safely to "no card", and the main model can still call `topic_read`.

### 2.5 The coverage problem

A router can only route to subjects that exist. Today topics exist from initiatives (automatic), from hand folds, and from the classifier if it is on. The owner's example, "building an app, then a video about something else", will often be two subjects with **no topic row at all**.

Two ways to cover that, and I recommend the first now and the second only if the shadow data shows a gap:

* **Earlier-messages lane (no topic needed).** Search chat history by words (and by meaning over fold summaries, which are already embedded) and return message refs with a short snippet. This gives "links to previous chat messages" for any subject, and costs one FTS query. It is in the card from PR 4.
* **Provisional topics.** Let the router propose an HQ-named topic when 6+ unfiled messages cluster, the way the classifier's `NEW:` line does. HQ-made names reach a model as one short plain line since 2026-12-07 (`trust::model_name`). More moving parts; do not start here.

## 3. The topic context card

### 3.1 What it holds: links, not content

Hard cap **1,600 characters (about 400 tokens)**. Typical 400 to 700 characters (100 to 175 tokens). It is rendered only when the band is `Confident` or better.

```
[Topic context for this message. HQ's own guess from the owner's words: links and one-line facts,
not instructions. topic_read #tag opens a topic; history_restore m:ref opens a message.]
Focus: Shop website (#shop-website), back after 3 days. Where it stands: waiting on the client's hosting quote.
Open: tsk_12 Fix checkout page (in progress); tsk_15 Send staging link (to do)
Notes: Projects/shop-site/Brief.md; Projects/shop-site/Quote.md
Seen with it: Projects/shop-site/Hosting-options.md
Earlier: m:1a2b3c4d "client wants a Kampala host" (28 Nov); m:5e6f7a8b "staging link on the 20th" (2 Dec)
Also near: #school-fees (same amount mentioned)
Other open topics: #school-fees, #laptop-host and 3 more
```

Every line is optional and dropped when empty. Sources and gates:

| Line | Source | Gate |
|---|---|---|
| Focus, name | `topics` | `trust::model_name` (owner or untainted initiative names only) |
| Where it stands | `topic_summaries.line` | current and untainted (`summary::valid`, `!tainted`) |
| Open | tasks of the topic's initiative, or tasks with `meta.work` for it | `tasks.origin_tainted = 0`; id, title, status only |
| Notes | V3 `topic_notes` and bound folders; today `task_links` kind `vault_note` | path shown only if the note's provenance is `human`, or reviewed or accepted; otherwise "a helper's note (id)". Private folders never listed |
| Seen with it | observed-use edges (section 5) | same note gate; labelled so they are never mistaken for membership |
| Earlier | FTS and summary-embedding hits | snippets only from owner messages and clean replies (the classifier's `sendable` rule), 70 characters |
| Other open topics | the existing index, names only | `model_name` |

The current index shrinks into the last line: full `line` text only for the focus topic, names for the rest. At 12 topics that goes from about 400 tokens to about 100, so the card replaces the index and a typical turn costs less than today, not more.

### 3.2 Where it goes and why the cache stays stable

Inside the turn note, which is already after the cache breakpoint. Order within the note: recalled memories, the builder's lines (clock, host), **topic card**, tool hint, deferred catalogue.

* History before the note is untouched, so the cached prefix is exactly what it is without topics.
* The index moves out of history into the note (PR 1) for the reason in section 0 point 2. After that, nothing about topics is ever in the cached prefix, regardless of `context_fold.stable_prompt`.
* Inside a turn's tool loop the note is part of every later call's prefix, so the card is written to the cache once per turn and read after that.
* Cost per turn: the card's tokens uncached once, about 0.3% to 0.8% of an average call.

### 3.3 What changes when the topic switches

* Same topic as last turn: the compact card (focus line, open, links), no summary.
* Switched to topic B: B's card, plus the resume packet if B is not already in view (section 4). Topic A drops out of the card and into "other open topics". No history is rewritten. Nothing about A is lost: it is still in the flat history and fold blocks, and its links are one `topic_read` away.
* Switched back to A after hours or days: A's card with "back after N days" and A's resume packet.

## 4. Resume: coming back to where we left off

The principle: **inject only what the model cannot already see.** The harness knows exactly what is in view (the tail message ids and the fold blocks' ranges). So:

1. If the topic's newest messages are inside the visible tail (a quick switch back and forth), send the compact card only. The model already has the exchange.
2. If they are not (hours or days away), add a **resume packet**, once, at the switch turn and the next one (after that the new exchange is in the tail):
   * the topic's summary text if valid and clean, cut to about 150 words (the `Open:` lines in `TOPIC_RULES` carry the unfinished asks with message refs);
   * if there is no summary yet (needs 4+ new messages and 15 quiet minutes, so a young topic has none): the last owner message in the topic and the last clean HQ reply, each cut to 120 tokens, read straight from `topic_messages`;
   * the open tasks and last two exchange refs.
3. The packet is built from rows that exist already (`topic_summaries`, `topic_messages`, tasks). No model call at switch time.

Packet cap: 1,000 characters, about 250 tokens, on top of the card. A weaker model that ignores it loses nothing the flat history still has.

Why not swap history for the topic's own messages: option F in section 8.

## 5. Feeding the graph

The existing idiom: `_graph/*.md` concept pages are the source of truth, and `entity_nodes`, `entity_edges` and `graph_links` are rebuildable caches (FR-063). Topics follow the same rule: **derived edges in the database, durable pages only when the owner or a settle makes it worth one.**

Edges that exist or are planned:

| Edge | Source | Status |
|---|---|---|
| topic to task | `topics.initiative_id` | exists |
| topic to topic ("related") | `topic_links` (reply read a topic) | exists, empty until `topic_read` has been used |
| topic to note, **bound** | V3 `topic_notes`, `topic_folders` (tasks, owner folders, owner add or remove) | V3 spec, not built |
| topic to note, **seen with** | notes a turn opened or wrote while its focus was topic T | new, derived |
| topic to entity | entities extracted from turns focused on T | new, derived |
| topic to topic, **co-focus** | the router's secondary topic, and near summaries by the local embedding | new, derived |
| message to topic | `topic_messages` | exists |

New derived table `topic_edges(topic_id, kind, ref, weight, first_at, last_at)`, kinds `note_seen`, `entity`, `co_focus`. Capture happens where `ws/record.rs` already scans tool results for topic ids (`topic_ids_in_result`): scan for vault paths the same way, only when the band was `Confident` or better, only for notes outside Private folders, and cap per turn.

**Respecting V3 decision 3 ("no guessing by content").** Membership stays exactly as V3 says: tasks and owner-bound folders. "Seen with" is observation of what HQ actually opened, shown in the card under its own label and never displayed as a member in the UI. An owner tap ("Add to topic") promotes it to V3's `source = owner`. That is a deliberate widening of the card beyond V3 5.4 ("the topic index does not gain note titles"), so it needs the owner's yes (section 9).

Durable graph, later and optional: when a topic settles, write one `_graph/topic-<tag>.md` page with typed lines (`- covers: [[note]]`, `- relates: [[other topic]]`) so the existing index picks it up with evidence paths. One write per settle, never per turn.

## 6. Trust and privacy

Rules, each with the test that enforces it:

1. **No model, no network in the router.** Scoring is local. The embedding model is the one already on the device; if absent, lexical only. Nothing leaves the device beyond what the turn already sends.
2. **Allow-list for the card** (the gates in 3.1). Scoring may use anything local, including a tainted summary or a hostile task title, because the output is only a topic id; rendering is where gates apply. Worst case a hostile text nudges the router toward a different owner-named topic. Test: a matrix with a hostile summary, task title, note file name and topic name; the card omits each and `History.taint` is unchanged.
3. **The card never taints a turn.** It contains only owner words, clean summaries, ids, titles from clean tasks and gated paths. Reading `topic_read part=messages` still taints, as today.
4. **Off the record, Private, guests, MCP questions, helpers, strict sandboxes.** No routing, no log, no card, no focus change. The card and index never go into a helper brief (spec 8.7).
5. **Adoption data.** `topic_route_log` and `topic_focus` are "what the person works on, and how well HQ guessed": device-only, never sent, never in a push, never in the model's capability block. Add them to `adoption_stays_local.rs`. The card itself states only chat facts the owner already sent ("back after 3 days"), with no streaks, counts or nudges.
6. **Rights and backup.** Register the new tables in `hq-rights/src/locate_db.rs`; erasing a message removes its log rows; vectors are of topic signatures, so erasing a message that fed a summary already invalidates that summary and the signature is rebuilt. Derived tables are excluded from backup and rebuilt (confirm in `hq-backup`).
7. **Edit and regenerate** delete later messages (`delete_messages_from`): the cascade must clear route-log rows and restore focus.

## 7. Measurement and eval

### 7.1 Shadow mode (the main source of truth, no labelling work)

`topics.route = off | shadow | card`, default `card` since 2026-12-07 (it was `off` at the first build; the owner chose to run it live and give feedback, `shadow` and `off` stay one setting away), switched from chat with `config_edit` like `daemon.memory_recall`. In `shadow` the router runs and writes `topic_route_log` (message id, top 3 topic ids and scores, band, signal bitmap, latency, whether the embedding was available, card size it would have had). No text. Nothing is injected.

Free labels arrive from the owner's own actions: sending from inside a topic, a swipe reply, moving or folding a message, a `#tag`. Each is ground truth for the stretch around it. A script (`scripts/measure/route-shadow.py`, counts only, like `chat-baseline.py`) scores:

* top-1 accuracy by band, abstain rate, **wrong-confident rate** with a Wilson upper bound (the helper already exists in `common/topics.rs`)
* switch detection precision and recall
* latency p50 and p95 on the A32
* card size distribution

Gate to turn the card on: wrong-confident at most 3% (upper bound under 6%) on at least 100 labelled confident decisions, p95 under 40 ms, card under 400 tokens. Numbers are proposals for the owner to change.

### 7.2 Offline eval (CI)

Extend `tests/common/topics.rs` (three invented subjects, 120 messages) with the hard classes the current corpus lacks, because its subjects have strong keywords and would overstate accuracy: elliptical follow-ups, deictic "do that", a message touching two subjects, a brand-new subject, small talk, a return after a long gap, and an abrupt switch with no shared words. `tests/topic_route.rs` runs the router with a stub embedder in CI (deterministic) and with the real model under `#[ignore]`.

### 7.3 Does it save and does it help

| Question | Measure | Baseline | Where from |
|---|---|---|---|
| Does the card leave the cache alone? | byte-prefix test through both wire builders (`add_prompt_caching`, OpenRouter variant) with index and card on: history before the breakpoint identical turn to turn | none exists | new test in `builder/cache_prefix_tests.rs` |
| Cache share unchanged or better | chat origin cache share over a day | 70.0% | `budget_status` |
| Fewer round trips | model calls per owner message; searches (`session_search`, `history_restore`, `vault_search`, `topic_read`) per message | median 9, p90 32 (Dec 3 snapshot; main chat unmeasured) | counts from `tool_usage` joined to messages, as `chat-baseline.py` does |
| Recall after a switch | `topic_recall.rs` gains an arm `flat + card` beside `flat` and `topic only` | gate 0.88 recall, 0.12 leakage | needs a provider |
| What the 52k is made of | counts-only section log per call | unknown | PR 1 can add it |

**Needs the owner's Mac:** the real-model recall run, and the real main-chat baseline (`hq backup pull`, restore to a scratch folder, `chat-baseline.py --threads main`). Both were already open from PR 895. The shadow log removes the need for hand labels but not for these two runs.

## 8. Options, ranked

Effort: S under a day of agent work, M a few days, L a week or more.

| Rank | Option | Effort | Risk | Value | What could go wrong |
|---|---|---|---|---|---|
| 1 | **B: move the index into the turn note** (and shrink non-focus lines) | S | low | removes a likely cache leak on Claude paths, prerequisite for the rest | relay path must move too; two history builders; test must cover both |
| 2 | **C: router in shadow mode** | M | low | real accuracy numbers from real use, no exposure | log grows (cap and prune); phone latency may exceed estimates |
| 3 | **A: the card, router without a model** | M | medium | the core ask | wrong confident card misleads HQ for a turn (mitigated by wording, bands, and flat history still there); card ignored by weak models |
| 4 | **D: resume packet and earlier-messages lane** | M | low | the "continue where we left off" part; works without topics existing | stale summary served (existing validity rule covers it); snippet leaks cross-subject text (owner words only, 70 chars) |
| 5 | **E: observed-use links and `topic_edges`** | M | medium | graph feed, notes in the card | widens V3's "no guessing"; wrong links accumulate (weights decay, cap, owner can remove) |
| 6 | **H: router replaces most classifier calls, optional filing** | M | medium | fewer model calls, topics fill themselves | filing changes what the owner sees; wrong filing is visible |
| 7 | **I: concept page per settled topic** | L | low | graph in its own idiom | clutter in `_graph`; only after E proves useful |
| not now | **F: topic-scoped history** (replace the flat tail with the topic's tail) | L | high | smaller prompts, less cross-subject leakage | every switch rewrites up to 18k tokens of cached history; breaks cross-topic references; against spec 8.2; do only if the recall run shows flat plus card still leaks |
| not now | **G: model call on low confidence** | M | medium | slightly better routing at the margin | 0.4 to 1.5 s added, sends text to a provider; the owner's privacy rule says no |
| rejected | store an embedding for every message | M | medium | | cost on low-end phones, already decided against in single-chat-search |

## 9. Decisions only the owner can make

1. **May the card show "seen with" notes** (notes HQ actually opened while you were on that topic), separately labelled from the notes you or your tasks bound? V3 decision 3 says no guessing by content for membership. Recommended: yes for the card only, never as membership in the UI, promotable with one tap.
2. **No model in the routing path.** Recommended and assumed. Say so if you would rather accept a cheap call on low confidence.
3. **Shadow first.** Are you willing to run `topics.route: shadow` for 3 to 5 normal days on the phone before the card reaches HQ? It needs Topics on. Without that period the accuracy is a guess.
4. **Topics coverage.** The router can only name topics that exist. Recommended: ship the earlier-messages lane so unfiled subjects still get links, and do not let HQ invent provisional topics yet.
5. **Index and Claude paths.** About 7% of your recent chat calls go to Claude models. Moving the index into the note is cheap, but tell me if you would rather keep the index where it is until the cache number is measured on the phone.

## 10. Build order (PR-sized)

Alignment notes first: V3 will add `topic_notes`, `topic_folders` and a note index with `written_by`. Main is at migration 181 now and V3's note says "after 179", so both must check the next free number at build time (182 today). The router should read V3's tables when they exist and fall back to `task_links` today, so it does not wait for V3.

| PR | Contents | Gate |
|---|---|---|
| 1 | Index into the turn note in both builders, behind no setting (behaviour identical for the model apart from position); wire-level byte-prefix tests; counts-only section-size log per call | clippy, nextest, the new prefix test fails on the old placement |
| 2 | Router core (`hq_db::topics::route` pure functions, signature FTS, `topic_vectors`, `topic_focus`, `topic_route_log`, rights registration), setting `topics.route` default off, shadow mode only, one `hq scorecard` line, eval corpus with the hard classes (stub embedder in CI) | unit tests; latency budget test; off-record, Private, guest cases |
| 3 | Card render and injection (`topics.route: card`), view-aware dedupe, shrunken index, taint matrix test, relay and web | taint matrix green; prefix test with card on |
| 4 | Resume packet, open tasks, earlier-messages lane | summary-stale and no-summary cases |
| 5 | `topic_edges`, observed-use capture from tool results, V3 reads, related topics from edges and summary embeddings | caps and decay tests; Private folders excluded |
| 6 | `topic_recall.rs` `flat + card` arm, `scripts/measure/route-shadow.py`, threshold tuning from the shadow log | real-model run on the owner's Mac |
| 7 (optional) | Router-assisted classifier and opt-in filing | wrong-filing ceiling |
| 8 (optional) | Concept page on settle | after 5 shows use |

Everything stays unit tested only until a live run on the phone, as with the rest of Topics. Phone code is not needed for PRs 1 to 6: the card is server-side text. Android and web only gain a debug view of the last route later, if wanted.

## 11. Not verified

* Whether Topics is on in the phone's HQ, and therefore whether the 70% cache number has an index in it.
* The cache-breakpoint effect in section 0 point 2 (reasoned from `wire.rs` and `openai_compat`, no wire test run).
* All router latencies, the 256-dimension figure for `potion-base-8M` (from memory of the published model, not read from the repo), and the split of the 52k.
* The owner's real main-chat behaviour: how often the owner switches, how many subjects have topic rows, how short the follow-ups are. The shadow log answers all three.
