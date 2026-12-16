# Reading a whole repository from the phone

> **Retired.** The `hq_coder` tool, the `edge-task` queue and its daemon task were removed in slice 5 of the edge harness work. Coding on GitHub from HQ is now `harness_session_spawn` with `harness: "hq-edge"` (`crates/hq-tools/src/harness_session/edge/`). Kept as a record of the design.


Study and first build, 2026-12-08. The daily flow: on a low-end Android phone (a Galaxy A32), have HQ get a repository onto the phone, then fan out helpers to read it and come back with a deep analysis. Everything below was run, not guessed, except where it says "estimate" or "only the A32 can confirm".

## What already existed (and one correction)

It is easy to assume the mobile coder works off-device. It does not: `hq_coder` runs HQ's own worker inside the phone's HQ process. The worker calls `github_clone`, which downloads the default branch's tarball over HTTPS (no git, no gh), unpacks it as untrusted input under `$TMPDIR/hq-github-clones` (the app's cache folder on Android), and starts sub-agents confined to that folder with file tools and no shell. It then publishes a pull request. So the clone, the private-repo access (the GitHub App's scoped token, which the model never sees), the confinement and the budget ledger all exist. What was missing was the read-only, many-slices, note-at-the-end version of the same machinery.

## What I measured (Linux container, x86, a scripted model, the real `hq` in the mobile profile with no git, gh or ripgrep on PATH)

The test repository was HQ's own repository at 4b76abf, as a stand-in for a big private repo.

| Thing | Number |
|---|---|
| Download (tarball) | 18.4 MB; `gh api` fetched it in 2.5 s from here |
| On disk after unpack | 4,981 files, 62 MB (49.7 MB of file bytes) |
| Readable text (no media, locks, minified) | 41 MB in 4,886 files, about 10.3 million tokens at 4 bytes a token. One agent cannot read it, a dozen cannot either: the answer is to read the parts the question needs |
| Unpack, release build | 1.8 to 3.4 s (gunzip alone is 0.3 s; the rest is hashing and the secret scan the write path needs). A debug build took about 30 s, so only release numbers count |
| A32 speed | Geekbench 6: 415 single, 1,304 multi (Helio G80; 4, 6 or 8 GB RAM) per [phonesdata](https://phonesdata.com/en/smartphones/samsung/galaxy-a32-5459177/geekbench/). My estimate, not measured, is a modern server core runs four to six times faster per thread, so expect roughly 10 to 20 s to unpack plus the download |
| Search without ripgrep | the pure-Rust fallback grepped the whole 62 MB tree in 0.2 s (debug build). Not a bottleneck |
| Memory per helper | hub RSS rose about 35 MB on the first fan-out turn, then about 2 MB per extra helper (4 helpers: +39 MB, 20 helpers: +35 MB; 20 at once finished in 17 s with a 4 s model). Not RAM-bound; the limits are provider rate limits, the radio and heat, which I could not measure |
| A helper's request, before | 11 tools (including write, edit, rollback and "start more helpers") = 15.9 KB of schemas + 7.9 KB system = 23.8 KB on every step |
| A helper's request, after | 5 tools = 3.2 KB + 7.5 KB = 10.7 KB (-55%). For six helpers at 15 steps (steps are an assumption) that is about 1 MB of upload instead of 2.1 MB, which matters on mobile data |
| What the parent sees of a helper | 200 characters. The rest comes through `subagent_run_result` (4,000 characters a page). Six helpers answering in 300 words is about 13 KB, about 3,500 tokens, into the parent |
| The clone reply | 1.5 KB with the new reading map |

## What was wrong (found by running it)

1. The "read-only explorer" role was a sentence in its prompt. In the real run it had `write_file`, `edit_file`, `rollback_file` and `spawn_subagents`. A write inside the clone raised an owner approval card in a chat that had read outside text, and the helper then sat 60 s waiting. Both the safety claim and the noise are fixed: an explorer now holds `read_file`, `find_files`, `grep`, `list_dir` (and `load_skill`).
2. A phone cannot tell how a 10-million-token repository splits. `github_clone` returned a path and a file count only.
3. Nothing pointed a phone at the clone tool or the helper tool for "read through this repo", and the edge coding worker's skill fired on every `github_clone`, which is the pull-request flow.
4. Findings had no stable link target; the default branch moves.

## Built in this change

- Explorers are really read-only (`READ_ONLY_DENIED_TOOLS`), and told they cannot start helpers.
- `github_clone` returns `reading` (readable size and a compact line per folder, big folders split one level) and `permalink_base` (the GitHub address of a line at that commit). Computed from the base record the fetch already wrote, no second walk.
- `github_clone` has a search hint for "analyse a repo", "review the codebase" and so on (a test covers four phrasings), and its description points at `load_skill repo-analysis`.
- The `repo-analysis` recipe ships bundle-only, so it adds nothing to the system prompt (the skill catalog was at 4,095 of 4,096 bytes): clone, pick at most six slices from the map, one `spawn_subagents` call with `max_concurrent: 4`, collect with `subagent_run_result`, write a note under `Notebooks/Projects/<repo>/` with the commit and `file:line` permalinks and a "Not read" list.
- The edge worker's skill no longer lists `github_clone` as a hint.
- An ignored timing diagnostic (`tarball_bench_times_a_real_unpack`) with its opt-in command in the test.

## Ranked plan for the rest

1. **Check the flow on the A32 once** (see the list below). Nothing else should be built before this, because every later item depends on whether the hub survives a few minutes with the screen off.
2. **A durable analysis job**, if the A32 check shows kills mid-run. Reuse `coder_jobs`: kind "analysis", one checkpoint per finished slice, the job budget and the budget-move controls from PR 1073, the Helpers cards, and the kill-and-resume path. Output is the note, not a pull request. Medium-large. Not worth building before item 1.
3. **A `ref` for `github_clone`** (branch, tag or commit) so a pull request branch or an old release can be read. It must mark the checkout read-only so `github_write` refuses it. Medium.
4. **Hand big or history-heavy questions to a computer**. The phone answers "how is this built" well. Blame, old versions, running tests, or a repository over roughly 3 million readable tokens go to a helper on the Mac or VPS (`harness_session_spawn`, strict isolation, report back through `report_done` and the finish record from PR 1099, which lanes that can report only: cursor, agy and pi cannot). That is one more step in the skill when `host_list` shows a connected computer; no code needed yet.
5. **A free-space check before the unpack.** The only limits are 256 MB down and 1 GB unpacked, sized for servers. Small.
6. **A phone default for helper concurrency** in code (the engine's default is 20). The recipe asks for 4. Only worth a code cap if the Copilot lane returns 429s with four streams, which only the A32 can show.
7. Skip binaries on unpack (about 20 MB of this repo's 62 MB is media). Disk only, low value.

Not built, on purpose: helpers writing their findings straight into the vault (keeps the parent's context small, but the parent only takes about 3,500 tokens for six helpers, so it is not needed yet), and any new tool for the parent.

## Only the real A32 can confirm

1. A clone completes into the app's cache folder, how long it takes on mobile data, and how much free storage is left.
2. The hub keeps running for a 3 to 5 minute analysis with the screen off. Android freezes a cached app about 10 s after it leaves the screen and closes its sockets ([Android docs](https://source.android.com/docs/core/perf/cached-apps-freezer), Android 14 and newer; the A32's Android version decides whether this applies).
3. Four parallel streams on the Copilot lane without rate-limit errors, and battery and heat over ten minutes.
4. That a real phone model, given "go through my repo", follows the hint to `load_skill repo-analysis` and then fans out. My tests prove the hint ranker names the tools and the recipe loads; they do not prove a model's judgement.
5. Mobile data per analysis (the app's TrafficWatch shows it).
6. The quality of 300-word helper answers on a real model, and how many steps they take (my 15-step figure is an assumption).

## Risks to know

- A note written from repository text is agent-written, so later reads of it are untrusted and taint the chat (by design). `vault_write_note` after outside text is a known open gap in the injection eval, so the recipe tells HQ to treat file text as data.
- The chat that cloned stays tainted while the clone reply is in the model's view. That is the existing rule for outside text.
