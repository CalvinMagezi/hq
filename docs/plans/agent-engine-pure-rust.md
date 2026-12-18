# An agent-first browser engine in Rust, and whether to build the whole browser

Status: research and design, 2026-12-08, second round. Nothing here is built. Three throwaway spikes were
run (section 3); their sources are in the project folder under `research/agent-engine-spikes/`, not in
this repository. It builds on `docs/plans/e2e-browser-testing-and-desktop.md` (round one: a Playwright and
Chromium test lane, and why not to rewrite the desktop UI natively) and on `docs/plans/agent-browser.md`
(the October reading-browser study). Written for one reader, the owner.

Round one asked "which engine should the test lane drive". This round answers the bigger ask: build the
agent's browser tool in Rust from the ground up, and think about owning the whole browser experience.

## The answer

**Build it, as a purpose-built agent engine in its own repository, and keep Chromium as the truth lane.
Do not build a general browser for people.** In order:

1. **The engine is worth building, for reasons Chromium cannot give.** Not speed, not fidelity: it can
   be deterministic by construction, forked like a process, and it can enforce "this secret never leaves"
   as a guarantee instead of a convention. Those four properties (replay, fork, secret labels, an event
   log that is the recording) are exactly what a software factory's test stage lacks, and each needs the
   engine's internals.
2. **It cannot replace Chromium as the oracle.** The owner's users run Chromium-family browsers on low-end
   Android. A pass in our own engine says "works in our engine". So the engine's divergence from Chromium
   becomes a feature: the same flows run in both, and every difference is either an engine bug (an agent
   fixes it, with a perfect fitness function) or an app that leans on a browser quirk (a real finding).
3. **Adopt the layers that already exist in Rust, write the engine core and the agent layer.** html5ever,
   Stylo, Taffy and a paint backend exist and are maintained; Blitz already composes them. The JavaScript
   engine is the weak layer: Boa is pure Rust and correct but slow (measured below). The long tail of
   DOM and web APIs is where most of the writing is, and it is the part a factory builds best.
4. **Target a corpus the owner owns, not "the web".** HQ's web app and the owner's other web apps are a finite
   compatibility target. Everything outside it degrades to the Chromium lane. That is what makes this a
   months-scale stream and not a decade.
5. **"The whole browser experience" should mean a viewer and a workbench, not a daily driver.** A window
   to watch and take over a lane, tiles in the desktop app, and later maybe HQ's own UI rendered by the
   engine. A replacement for Safari or Chrome is neither achievable nor useful to the owner, and I would
   push back on it as scope.
6. **Separate repository: yes**, created by the owner (my access here covers `calvinmagezi/hq` only),
   consumed by HQ as a pinned, hash-checked worker binary behind the `e2e` tool from round one.

The rest of this document is the evidence, the design, the plan with gates and kill criteria, and what
only the Mac can settle.

## 1. Reframing: two jobs that want opposite things

| Job | What it needs | Which engine fits |
|---|---|---|
| **Agent as a user of the web** (read, navigate, fill, act, research) | Cheap, fast to start, small output, safe against hostile pages, fine with approximate rendering | A purpose-built agent engine |
| **Test as an oracle** (does this behave the way real users' browsers behave?) | Fidelity to Chromium and WebKit, the browsers people actually run | Chromium and WebKit, driven through Playwright |
| **Test as a factory stage** (many cheap, repeatable, reviewable runs) | Replay, fork, density, evidence a worker cannot forge, no secrets in artifacts | An engine we own, checked against the oracle |

Round one covered row two well. Row three is where an own engine pays, because those properties live
inside the engine and cannot be added from outside a Chromium process. Row one is the original ask.

The oracle problem decides the architecture: **two lanes behind one tool.** The `e2e` tool takes an
`engine` argument: `own`, `chromium`, or `both`. `both` runs the same flow in each and returns the
differences. Fast, dense, replayable runs use `own`; release gates and anything visual use `chromium`.
Round one's runner is therefore not thrown away: it is the first backend and the on-ramp.

## 2. What exists, and who has done this

| Piece | State (read, not run, unless marked) |
|---|---|
| **Ladybird** | C++ engine, alpha 2026-11-23, macOS (Apple Silicon) and Linux. Since February its JavaScript engine is being ported to Rust: about 25,000 lines in about two weeks, done with Claude Code and Codex under human direction, 52,898 test262 tests and 12,461 of its own tests with no regressions, bytecode byte-for-byte identical to the C++ output. The rest stays C++. It stopped taking public code contributions in June. Not embeddable as far as I found |
| **Servo** | Rust engine (JavaScript through SpiderMonkey, which is C++). Releases 0.4.0 (June) and 0.5.0 (July 2026), an embedding API with `WebViewDelegate`, partial WebDriver, a C wrapper being designed. Real sites such as lichess and Zulip render much better than before; Google Maps still has interactivity problems |
| **Blitz** (Dioxus Labs) | HTML and CSS renderer: Stylo for CSS, Taffy for layout, Parley for text, html5ever for parsing, Vello for paint. Version 0.3.0-beta.6 (2026-11-27), Apache-2.0 or MIT. Calls itself beta with many bugs and missing features. No JavaScript of its own. Non-goals include localStorage and WebSockets |
| **Boa** | Pure Rust JavaScript engine. 0.21 (Oct 2025) passed 94.12% of test262; 0.22 exists (Aug 2026). Has fetch, timers, queueMicrotask. A garbage collector rewrite is still ahead. Partial Intl |
| **Nova** | Pure Rust JavaScript engine, 1.0.0 on 2026-03-15. Regular expressions lack lookahead, lookbehind and backreferences, no sparse arrays, no WebAssembly, and its own README says it is not fast |
| **Obscura** (studied in October) | About 170,000 lines of Rust, mostly one author in months, V8 for JavaScript, a CDP server and an MCP server. Agent-first in spirit; weighed and rejected as a dependency in `agent-browser.md` for weight and for shipping stealth by default |
| **Cloudflare's Kitesurf** | Agent-first browser service: Blitz and Stylo for HTML and CSS, page JavaScript in V8 isolates (Boa only for `eval`), all network egress through one policy component, every session fresh, speaks CDP. About 215,000 web-platform tests passing. Against Chromium: 3 to 4 times less CPU, 5 to 7 times less memory, 1.7 to 1.8 times slower wall time. The important lesson: a serious team built the layout and style half in Rust and did **not** make the JavaScript half pure Rust |
| **sol, Falco, `we`** (hobby projects, 2026) | From-scratch Rust engines of roughly 31,000 and 36,000 lines (sol, Falco) that render pages to PNG with their own tiny JavaScript interpreters. Both say plainly the JavaScript is limited (no real regular-expression engine, no real async functions in Falco; an ES subset in sol). `we` is a zero-dependency macOS engine built to test the limits of Claude. Read from their own pages; I ran none. The lesson: a basic engine is a weekend-to-months project, and the cliff is JavaScript and the DOM, which is exactly where this plan spends its effort and its gates |
| **browser_oxide** | Rust workspace of 15 crates, V8 and BoringSSL underneath, pre-1.0, three stars. Research grade |

Two patterns stand out. First, nobody has shipped pure-Rust style and layout **and** pure-Rust JavaScript
at scale, so that combination is genuinely unproven; the JavaScript engine is where the shortfall is.
Second, the strongest evidence for AI-built engines is Ladybird's port, and it succeeded because it had a
reference implementation and a conformance corpus to check against. That is the condition to recreate.

## 3. What I measured

All on this Linux container (4 cores, 16 GB), Rust 1.97, release builds. Sources in the project folder.
None of it was run on a Mac.

**A. A pure-Rust page render, no GPU, no browser.** Blitz (html5ever, Stylo, Taffy, Parley) with the
`vello_cpu` painter, a 390 by 844 phone viewport, a test page with flexbox, grid, a shadow and a button:

| Step | Time |
|---|---|
| Parse, style and layout | 17.7 ms |
| Paint on the CPU | 3.6 ms |
| Release binary | 23 MB |
| Cold build of the whole set | 2 min 19 s wall, 8 min 24 s CPU |

The picture is `research/agent-engine-spikes/blitz-headless-render.png`: layout, rounded corners,
shadow and fonts are right. One visible flaw: the text input drew as a bare box at the wrong width with
its placeholder missing. A reminder that this is a beta renderer. Also an ecosystem warning: `blitz-paint`
still needs `anyrender` 0.15 while the newest `vello_cpu` backend wants 0.16, so I had to pin an older
backend to get it to compile. Pin everything.

**B. A pure-Rust JavaScript engine on real framework code.** React 18's server renderer builds a
1,000-row table (about 3,000 elements) and lodash sums a 20,000-element array. No DOM needed. The same
output string came out of every engine.

| Engine | Load React and lodash | Render the table | fib(27) |
|---|---|---|---|
| V8 (Node 22) | 10.7 ms | 16.8 ms | 35.6 ms |
| QuickJS (C) | 13 ms | 87 ms | 17 ms |
| Boa 0.21.1 (pure Rust) | 70 ms | 321 ms | 152 ms |
| Boa 0.22.0 (pure Rust) | 81 to 90 ms | 344 to 352 ms | 89 to 94 ms |

So pure-Rust JavaScript runs real framework code correctly, at about 4 times QuickJS and about 20 times
V8 on the framework render. Fine for a form and a dashboard in a test; painful for a heavy single-page
app on every lane. The newer Boa was not faster on the render. This is the number that decides the
"pure" question (section 4).

**C. Forking a warm page into lanes.** The parent process loads React and lodash once (27 MB resident).
Then it calls `fork()` sixteen times and each child renders the table.

| What | Result |
|---|---|
| Longest `fork()` call | 7.1 ms |
| Memory per lane (proportional share) | 13 to 17 MB, 22 MB resident |
| 16 lanes, all correct | 1.73 s wall on 4 cores (CPU-bound; 16 times 345 ms over 4 cores is about 1.4 s) |
| Chromium lane measured in round one | about 100 MB each, a different and trivial page, so compare loosely |

What this shows: a single-process engine can be snapshotted by the operating system. "Sign in once, fork
fifty lanes" becomes a system call. What it does not show: a real logged-in page is bigger than 27 MB,
`fork()` is delicate on macOS if any system UI library has been loaded, and CPU still bounds the burst.
It saves load time and memory, not computation.

## 4. The layers, and what to adopt and what to write

"From the ground up" needs a definition, or it becomes rewriting a CSS parser. My proposal: **pure Rust
code, adopting mature pure-Rust crates, writing the engine core, the DOM and web APIs, and the agent
layer.** Exceptions named in advance: the TLS crypto assembly under `rustls`, and the operating system's
windowing.

| Layer | Adopt or write | Why |
|---|---|---|
| Network, TLS, HTTP | Adopt `hyper` and `rustls`; **write the policy layer** | Origin allowlist, request budgets, the existing SSRF guard and pinned resolver from `hq-tools-web`, a cookie jar and storage of our own, no telemetry, an honest user agent |
| HTML parsing | Adopt `html5ever` | Servo's parser, hugely used, very conformant |
| CSS | Adopt Stylo | It is the one thing that makes CSS right. Writing a cascade (browser_oxide did) is a trap. I believe its licence is MPL-2.0, file-level, which an MIT repository can depend on; check before committing |
| Layout, text, paint | Adopt Taffy, Parley, Vello through Blitz; **contribute or fork** | The weakest fidelity area (the input flaw above). Own the fork, keep it rebased |
| JavaScript | Adopt Boa behind an HQ-owned runtime trait; keep QuickJS and V8 as optional swaps | The decision below |
| **DOM, events, web APIs** | **Write** | The long tail: DOM, events, forms, fetch and XHR, timers, URL, storage, history, MutationObserver and the other observers, crypto, streams, custom elements and shadow DOM, WebAuthn, later IndexedDB and workers. Spec text plus web-platform tests make this the most factory-friendly work there is |
| Agent layer | **Write** | Snapshot with stable refs, typed actions, the event log, secret labels, forks, lane accounting, the tool protocol |
| CDP shim | **Write**, small | Lets Playwright specs run on our engine, which is the bridge for differential testing |

**The JavaScript decision, stated plainly.** The owner's wish is pure Rust. The measurement says pure Rust
costs a factor of about 4 against QuickJS and 20 against V8 on framework code. My recommendation: **make
Boa the default and hold the swap open.** The engine talks to JavaScript only through a trait, so QuickJS
(a single C library, about half a megabyte) or V8 through `deno_core` can sit behind a feature flag for the
pages that need speed, and a faster pure-Rust VM can replace Boa later without touching an agent. Nobody
sensible has gone fully pure here yet (Kitesurf did not), so this is where "from the ground up" most
needs a gate, not a promise. If Boa's speed or conformance blocks HQ's own web app, the flag is the
escape, and a faster VM written by the factory against test262 is a defensible later stage, since
Ladybird just showed that a conformance corpus makes a port tractable.

## 5. Paths, ranked

| Rank | Path | What it is | Verdict |
|---|---|---|---|
| 1 | **A. Purpose-built agent engine** | Blitz, Stylo, Boa and our own DOM and agent layer, one process per page, in a new repository | Do this. Gives replay, fork, secret labels and the event log; small enough to own |
| 2 | **C. Chromium lane alone** | Round one's plan, nothing owned | Do this first and keep it forever as the oracle. It is also the on-ramp: value in weeks |
| 3 | **B. Servo-based** | Embed or fork Servo for a complete Rust engine with a real DOM already written | Watch, and use as a possible third lane. Its DOM and web APIs are the long tail we would otherwise write, which is its great attraction. Against it: SpiderMonkey is C++ and heavy to build, and Servo's threaded, multi-part design makes a deterministic clock and a clean fork much harder than a single-threaded engine we control. I did not measure its build or memory |
| 4 | **D. Own JavaScript VM from the start** | Write the VM too | No. Defer. Revisit with data from path A |
| 5 | **Ladybird as the base** | Build on or embed Ladybird | No. C++ with an embedding story I could not find, and closed to outside contributions. Useful as a third differential lane and as the model for how to do a factory-built port |

Paths A and C are not alternatives. C is built first and A is checked against it.

## 6. What "agent-first" buys, and what each property needs

| Property | Why a factory wants it | What it needs from the engine | Evidence so far |
|---|---|---|---|
| **Deterministic replay** | A failed run can be replayed exactly; the non-deterministic lane records its inputs and then freezes | A virtual clock, seeded randomness, network answers recorded by content, a logged event-loop order. All inputs at the engine boundary are recorded | Reasoned, nothing built. Only possible because we own the event loop |
| **Fork and rollback** | Sign in once and start many lanes; checkpoint before a risky step and undo | Single-process, single-threaded engine so the operating system snapshots it | Spike C |
| **Secrets as labels** | The guarantee round one could only approximate: a secret cannot reach a log, a trace, an agent result or a non-pinned origin | A label on a value that the network stack, the snapshot, the console and the log all honour. In-page script that reads storage gets a redacted view | Reasoned. This closes the `localStorage` token gap that made round one forbid raw `evaluate` |
| **Event log as the recording** | One typed, append-only stream (navigation, request, mutation, console, action, assertion) that a reviewer agent queries and the vault and graph can link to | The engine emits it natively. No trace-zip conversion | Reasoned |
| **Semantic-first output** | Agents read structure, not pixels; layout-only mode skips paint | The accessibility-style tree as the primary output; paint on request | Spike A shows layout in 17 ms and paint in 4 ms as separate steps |
| **Density** | Burst testing wants many lanes | One process, no GPU process, no compositor | Spike C: about 15 MB per forked lane on a trivial page. Kitesurf reports 5 to 7 times less memory than Chromium; browser_oxide claims about 79 MB a page against 1 to 2 GB for a Chrome tree (its own measurement) |
| **Policy in the engine** | Origin allowlist, CPU, memory and time caps per lane, no stealth | Accounting in the engine, egress through one door (Kitesurf's lesson) | Reasoned |
| **The engine can be sandboxed** | Round one found Chromium may not start inside the helper sandbox. Our engine has no such conflict | Run it under the host's `sandbox-exec` with no network except the policy door | Reasoned. Must be checked on the Mac |

## 7. The whole browser experience: what to build and what to refuse

**Build:**
- A **window** for a lane (Blitz ships a winit-based shell with accessibility support) used as "Pop out",
  and **tiles** streamed into the desktop app's Browser wall. Take over means the lane pauses and the owner
  types.
- A **workbench**: lanes grouped by Topic, the event log as a timeline, replay with a scrubber, a
  differential view of the same flow in the two engines.
- Later, and only on evidence: **HQ's own web app rendered by the engine inside the desktop app**,
  replacing the WKWebView. That would give the native, one-process, agent-introspectable app the owner
  was reaching for in round one, with agents able to drive HQ's own UI through the same tool. It is a
  stage 7 idea, not a plan: it needs React on Boa, text editing and input methods, scrolling and
  clipboard to be good, and the typing-latency check from round one.

**Refuse:** tabs and sync, extensions, a password manager for people, PDF and media, WebRTC and WebGL,
printing, a Windows or Android build, anything whose test is "browse the open web like Chrome". Every
one of those is a team-sized long tail with no value for a factory. A page the engine cannot handle
opens in Chromium.

## 8. Why the factory is the right builder, and how the loop runs

An engine is the best-case workload for agents, because the truth is written down and executable:

- **test262** for the JavaScript engine, **html5lib-tests** for the parser, **web-platform tests** for the DOM,
  events, fetch, URL, storage and CSS, and **Chromium itself as a differential oracle** on the corpus.
- Ladybird's port is the existence proof: a reference, a corpus, small prompts, adversarial review by a
  second model. The recipe to copy is spec-step comments in the code, one narrow area per task, and a
  reviewer that is never the author.
- **A ratchet, like HQ's file-size allow list:** the list of passing web-platform tests is committed and
  may only grow; a change that drops one fails CI. That turns "make the engine better" into a loop an
  agent can run unattended overnight with a number that goes up.
- **The corpus** is the owner's: HQ's chat, notes and settings flows, then the first flows of the owner's other apps, each
  a Playwright spec that must pass on Chromium and, as the engine matures, on the engine.
- **Differential loop:** nightly, both engines run every corpus flow; each difference becomes a task with
  the two event logs attached. Fix, rerun, or classify it as an app quirk.

## 9. The repository

**Recommendation: a separate repository**, for reasons specific to this project:
- **Build weight:** the spike set took 2 min 19 s wall and 8 min 24 s CPU on four cores, in a workspace
  that already has about 45 crates and debug directories that reach very large sizes.
- **Different gates:** a web-platform test runner, a multi-gigabyte corpus and the ratchet do not belong in
  HQ's CI, which sends long runs to GitHub from a pushed branch.
- **Independent cadence and licence:** it can be MIT or Apache-2.0 on its own terms, and it is reusable
  beyond HQ if the owner wants.
- **A narrow seam to HQ:** HQ consumes one worker binary, pinned by hash and checked at start, behind the
  `e2e` tool and `HostBackend::browser`, the same shape as the re-exec worker proposed in `agent-browser.md`.

Against it: two repositories means coordination and a second copy of the scaffolding (`CLAUDE.md`, hooks,
gates, CI). That is a few days once and worth it. **I cannot create it:** this session's GitHub access is
limited to `calvinmagezi/hq`, so the owner creates and names it, or says go and attaches it. Sketch of its
layout: `engine-core` (DOM, event loop, event log), `engine-js` (the runtime trait, Boa host, bindings),
`engine-net` (policy), `engine-agent` (snapshot, actions, secret labels, forks), `engine-cdp`,
`engine-view` (the window), `conformance/` (runners and the ratchet), `corpus/` (our flows).

## 10. Staged plan, with gates and kill criteria

Estimates are mine, in factory time with the owner reviewing, and are low confidence beyond the first two
stages. The first stage is already half done by this study.

| Stage | What | Estimate | Gate to continue |
|---|---|---|---|
| E0 | **Feasibility spikes** (this document): render, JavaScript on React, fork | done | Numbers in section 3 |
| E1 | **Reader and actor, no page scripts.** Fetch under policy, parse, style, layout, semantic snapshot with stable refs, typed actions (click, fill, submit forms over HTTP), cookies, the event log, secret labels, the MCP tool, server-rendered pages and forms | about 3 weeks | 50 lanes on the Mac in under 2 GB; snapshot golden tests; the canary secret test from round one passes on the engine |
| E2 | **Page scripts.** DOM bindings on Boa for what React needs (document, elements, events, a first MutationObserver, timers on a virtual clock, fetch through the policy door, storage, URL, history) | 6 to 10 weeks | TodoMVC and a React Router demo run; then HQ's sign-in page boots in under 5 s p95 and under 150 MB |
| E3 | **Our apps.** HQ's chat, notes and settings pages interactive; the first flows of the owner's other apps; a CDP shim so Playwright specs run; the web-platform ratchet starts | 6 to 10 weeks | Corpus flows pass in both engines, or each failure is a classified difference |
| E4 | **Replay and fork.** Virtual clock, recorded network, event-sourced run log, forked lanes | 3 to 4 weeks | The same run replays identically over 100 repeats; 50 forked lanes from one signed-in page |
| E5 | **Differential factory loop**, nightly, then continuous | ongoing | Divergences fall over weeks; the ratchet only rises |
| E6 | **Viewer.** Pop-out window, tiles in the desktop app, timeline and replay | 2 to 3 weeks | the owner uses it for a day |
| E7 | **Optional: HQ's own UI in the engine** inside the desktop app | open | Only if E3 and the Mac checks show typing, scrolling and memory are good |

Roughly four to six months to the end of E3 if nothing goes wrong. That figure is a guess and should be
replaced by the measured pace at the end of E1.

**Kill and fallback criteria.**
- After E2, if HQ's sign-in page cannot boot within the limits on Boa, try the QuickJS backend; if that
  works, ship E3 with it as the default and a note; if neither works, stop the engine at E1 (reader,
  actor and server-rendered pages) and keep Chromium for single-page apps.
- If the web-platform ratchet has not risen for a month of factory time, the loop is not working; stop and
  look at the oracle, not at the agents.
- The Chromium lane is never removed. It is the release gate.

## 11. Risks, most serious first

1. **False confidence.** Tests pass on our engine and fail for users. Mitigation: Chromium gates every
   release, `both` mode, and divergences are tracked as work.
2. **JavaScript speed and conformance.** Section 3B. Mitigation: the trait and the swap.
3. **Scope drift into a people's browser.** Section 7 is the guard; the decision log should say so.
4. **A fork of a beta renderer.** Blitz is beta, and the version skew I hit in the spike is typical.
   Mitigation: pin everything, keep patches small and upstream them.
5. **Engine bugs as a security problem.** Hostile page code now runs in our engine, not Chromium's well-
   tested sandbox. Mitigation: run the engine under the host sandbox with egress only through the policy
   door, no files, no process spawn, and treat page text as untrusted as before.
6. **Maintenance.** An engine is forever. Keep it to the corpus, and keep the ratchet.
7. **The reversal of an earlier decision.** The retired list in the root `CLAUDE.md` bans browser
   automation. As in round one, this needs a written, bounded exception. It is a different thing from the
   retired stack (a testing engine for the owner's own apps behind one governed tool), but the rationale for
   the original retirement was not in the repository history, so I do not know what it guarded against.

## 12. What must be tested on the owner's Mac

1. The three spikes build and run on macOS (Apple Silicon): build time, render time, Boa numbers.
2. The Blitz render uses macOS fonts correctly; compare its output with Safari on the same page.
3. `fork()` from a warm engine process works on macOS, with no system UI library loaded.
4. The engine runs under `sandbox-exec` with no network and no home access (the Chromium problem does not
   apply).
5. A real HQ page, with both engines side by side: memory, time to ready, difference in output.
6. Blitz's winit window opens, takes input and reports accessibility on macOS.

## 13. Decisions for the owner

1. **Repository.** Create and name a separate repository for the engine (or say go and I attach it)?
2. **Definition of "pure".** Pure Rust code, adopting html5ever, Stylo, Taffy, Vello and Boa, with the TLS
   assembly and the operating system as the named exceptions, and a feature-flagged QuickJS or V8 swap for
   speed? Or no swap ever, accepting the speed?
3. **Scope.** Agree that "the whole browser experience" means a viewer and a workbench, with the
   open web in Chromium, and not a daily-driver browser?
4. **Order.** Start round one's Chromium lane (stage 0 and 1) now, and the engine's E1 in parallel, with
   the Chromium lane acting as the oracle from day one?
5. **The exception** to the retired-list rule, written into `CLAUDE.md`, limited to testing the owner's own apps.

If the answers are yes, the first thing to do is E1 in the new repository and stage 0 of round one in
this one, both at once.

## 14. Decisions taken (2026-12-08, evening)

The owner said yes to all five decisions in section 13 and added: the engine's repository is open source, and
it needs a unique name. Recorded:

1. A separate repository, public, created by the owner and attached to the project.
2. "Pure" means pure Rust code adopting mature crates, with a feature-flagged QuickJS or V8 swap for speed.
3. "The whole browser" means a viewer and a workbench.
4. Round one's Chromium lane starts now and the engine's first stage runs in parallel.
5. The written exception is in the root `CLAUDE.md` (one line, pointing at round one for the limits: the owner's own
   apps, test accounts only, origin-pinned, no real browser profile).

Because it will be public, the repository seed keeps personal names, hosts and private app names out of
every file. A ready seed (workspace, licence files, `CLAUDE.md`, ratchet, design and roadmap, CI, and a
tested `Secret` and `EventLog` in the core crate) is in the project folder under `engine-repo-seed/`.
