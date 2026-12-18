# End-to-end browser testing in the desktop app, and whether to go native

Status: research and design, 2026-12-08. Nothing here is built. One throwaway measurement was run
(section 2), and its script is not committed. Written for one reader, the owner: utility for the owner first.

Round two (2026-12-08, later the same day): `docs/plans/agent-engine-pure-rust.md` answers "build the agent's browser in Rust from the ground up". It keeps this document's Chromium lane as the truth lane and the first backend, and adds an own-engine lane beside it behind the same `e2e` tool. Section 10's native-or-web-view decision is unchanged for now; round two's stage 7 reopens it only if the engine can render HQ's own UI well.

Related, read first: `docs/plans/agent-browser.md` (the October study of an HQ-owned reading browser),
`docs/DESKTOP.md`, `docs/security/DESKTOP.md`, `docs/AGENT_HOST.md`, `docs/TASK_VERIFICATION.md`.

## The two answers

**1. E2E browser testing: yes, build it, but as a test lane that the Mac host runs and the desktop app
only watches.** Use Playwright with a pinned Chromium as the engine on day one, not a new engine. The hard
and valuable part is not the engine, it is (a) signing in without any secret passing through a model, and
(b) turning what an agent saw into evidence that task verification can trust. Ladybird, Servo and the
other engines are interesting and none of them is the bottleneck. Ladybird becomes a late, optional
smoke lane, nothing more.

**2. Native rebuild of chat, vault and settings: no.** Do not remove the web view for those three.
Do the front office / back office switcher now, as a re-grouping of the sidebar the app already has, and
join the two offices through Topics. The reasons, in one line each: the terminals are themselves drawn
in a web view (xterm.js), so "no web view" is not on offer without also replacing the terminal engine; a
native Mac client would be a third UI codebase next to a 60,000-line web app and an 80,000-line Android
app, with every UI pull request touching all three; and a native UI gives an agent nothing, since agents
read structure, not pixels. What agents need is one shared model of what is running, and that is a
host and database matter, not a toolkit matter.

## 1. What I could verify and what I could not

| Claim | Status |
|---|---|
| Repo facts (desktop app layout, hosts, `host_run`, taint, verification pipeline, graph tables, size of web and Android code) | Read from `main` at c4eb066 plus the open PRs 1085 and 1086. Verified |
| Headless Chromium via Playwright: launch time, per-lane memory, context isolation, trace size, virtual passkey authenticator | Measured in this Linux container (section 2). Not measured on a Mac |
| Ladybird: alpha on 2026-11-23, macOS Apple Silicon and Linux x86-64, a `WebDriver` binary exists | Read from ladybird.org, a news report and a third-party docs mirror of the source. I did not run Ladybird |
| Ladybird: BiDi, actions, screenshot fidelity, license text, embedding as a library | Not found in anything I read. Unknown |
| Servo: embeddable `servo` crate, WebDriver partly conformant, release 0.5.0 in July 2026 | Read from servo.org. macOS desktop support and real-site compatibility not confirmed |
| Lightpanda: no layout or paint, screenshots return text only, AGPL-3.0, telemetry on by default | Read from one third-party benchmark article (1.0.2). Not run |
| Tauri WebDriver on macOS (`tauri-plugin-webdriver`, MIT, claims native WKWebView support) | Read from its crate page. Not run. The WebdriverIO page says its other macOS route needs a paid key and suggests manual QA on macOS |
| Playwright WebKit is a patched upstream build, not Apple's WKWebView | Read from one third-party write-up; matches what I know. Not tested here |
| Chromium running inside `sandbox-exec` (the host's helper sandbox) | **Unknown, a likely problem.** Chromium sandboxes itself with Seatbelt and macOS does not stack it under another Seatbelt profile. Needs a Mac check |
| Whether Claude Code, driven through HQ's session MCP, refuses to call a login tool | Unknown. Needs a Mac check |
| Cost and effort figures in sections 8 and 9 | My estimates from how earlier threads in this repo went, not measurements |

## 2. A measurement worth having

One script, headless Chromium (Playwright's build 1243) in this container, a trivial local page.

| Lanes (one isolated context and page each) | Time to open and click in all | Whole Chromium memory |
|---|---|---|
| idle browser | 0.32 s to launch | 258 MB |
| 1 | 0.24 s | 389 MB |
| 4 | 0.41 s | 707 MB |
| 8 | 0.69 s | 1,122 MB |
| 16 | 1.35 s | 1,953 MB |

So about 100 MB and under 0.1 s per lane on a trivial page; a real app will cost several times that.
Cookies set in one context were absent in the next, which is the isolation that makes "burst, several
agents at once" cheap: one browser process, one context per agent. A trace (DOM snapshots, screenshot,
network) of a one-click run was 14 KB. A virtual passkey authenticator can be added over the DevTools
protocol, so passkey login of an app under test can be tested with no real device.

What this does not say: anything about macOS, headed windows, a real app, or WebKit. Treat the lane
budget as unknown until the Mac run in section 10.

## 3. The problem and the value (the product-manager read)

HQ's factory today ends at "the pull request is merged and CI is green". Nobody has looked at the
running thing. That gap is where a green build ships a broken sign-in or a chat that does not scroll.
The owner ships three kinds of web surfaces: HQ's own web app (also shown in the desktop window), the
the owner's other apps, and whatever the helpers build for the owner. For each, an agent that can open the page,
sign in as a test user, do the task, and hand back a recording and a verdict is worth more than another
unit test, because it checks what a person would actually meet.

Scale of the value, honestly: high for apps with accounts, payments and forms, where
the cost of a broken flow is real. Moderate for HQ's own UI, which one person uses and already looks at.
Low for anything with no login and no flow. So the first targets should be the two or three flows where
a break costs money or trust, not "test everything". That is the one question I want the owner to answer
(section 11), because it decides what the first specs are.

Also relevant to the owner's actual users: they are mostly on low-end Android phones, slow and sometimes
offline. A test lane that can throttle the network, shrink the screen to 360 by 640 and slow the CPU
checks the thing that matters to them, and desktop-only testing would miss it. That is a strong reason
to make Chromium the primary engine (the Android browsers are Chromium-based) and to keep the profiles
for "poor phone" first-class.

## 4. Engines, ranked for this job

The job is not "browse the web". It is "drive the owner's own apps, render them faithfully, record, and
run many at once". That needs real layout and paint, so the October reading-browser plan (no
JavaScript, then QuickJS) does not apply here; its own stage 4, "a generic CDP client for any installed
Chromium-family browser", is the matching idea, and it also fits the rule of not depending on any one
engine's vendor.

| Rank | Option | Verdict |
|---|---|---|
| 1 | **Chromium driven by Playwright**, pinned version, kept on the Mac, no auto-update. Headed when the owner watches, headless in a burst | Do this. Auto-waiting, trace viewer, codegen, video, device and network emulation, virtual passkeys, and the test-agent definitions all exist and are Apache-2.0. Writing our own would cost months and reach less. Cost: Node and a few hundred MB of browser, once |
| 2 | **Playwright's WebKit** as a second lane | Add after the first lane works, for Safari-class bugs. It is not the WKWebView the app uses, so a green run proves nothing about the desktop shell |
| 3 | **A small Rust CDP client** (talking to the same pinned Chromium) replacing Playwright | Only if the Node dependency hurts in practice. Keeps the door open; not now |
| 4 | **Tauri WebDriver plugin** on the app's own WKWebViews | For testing the desktop shell itself (sidebar, switcher, mods). Debug builds only, and macOS support is unproven. Stage 5 at most |
| 5 | **Ladybird** | Optional third-engine smoke lane once the rest works. See below |
| 6 | **Servo** | Watch. Rust and embeddable, which suits the repo, but I found no evidence it renders real apps well yet |
| 7 | **Lightpanda** | Reject for this job. No rendering, so no screenshots or visual checks; AGPL; telemetry on by default |
| n/a | Claude in Chrome, computer-use clicking | Already exist for human-in-the-loop work and are on the retired list for HQ itself; `mac:desk` typing covers the terminals. Not the test engine |

**Ladybird, thought through.** It is a genuinely independent engine, alpha since 2026-11-23, with a W3C
WebDriver server that starts a browser per session. Three things count against building on it now: its
own docs say site isolation must be off for WebDriver to work and make no security promises; the
developers say not to use it for anything sensitive, and a test lane that signs in is exactly that; and
none of the owner's users run it, so a pass or fail on Ladybird says little about them. What it could
honestly add later is an independent check that an app depends on standards and not on a Chromium quirk.
That is nice to have. Cost to try: about half a day on the Mac, listed in section 10 as optional.

**A line on dependence.** The owner's rule is as little third-party dependence as possible. The honest
position: Chromium and Playwright are a real dependence, chosen because the alternative is to write a
test browser, which is a larger dependence on our own time. Mitigations that are cheap: pin the exact
version and check its hash, run it with no auto-update, keep it inside the HQ-owned runner, and keep
every agent-facing call behind HQ's own tool so the engine can be swapped (rank 3 above) without
touching any agent. I believe Playwright sends no telemetry, but I did not verify that, and it should be
checked on the Mac with a packet capture before the first real run.

## 5. Where it lives: the host runs it, the app watches it

The repo already draws this line twice: the terminals live in a host of their own so shells outlive
the app, and `host_run background` puts long jobs in a pane. Test lanes follow the same shape.

- **The runner** is a managed child of the Mac host (new host methods under `browser.*`, in a new file,
  one match arm like `desk.rs`). It owns Playwright, the browser, the profiles and the artifacts. It runs
  with the app closed and can be started from the phone. It is the egress boundary: a lane may reach only
  the origins the run lists (the target, plus nothing else by default), enforced by routing in the runner,
  because a page an agent is reading may try to send the agent somewhere.
- **The desktop app** is the viewer. A Browser view in the back office shows each lane as a live tile
  (screencast frames over the local socket, the same trick as the live helper view), with Take over (the
  lane pauses and the owner drives) and Pop out (a real headed window). Playback opens the Playwright trace
  viewer, which is a web app and can be bundled.
- **Agents** reach it through one tool, `e2e`, with an `action` argument (the same shape as `host_run` and
  `my_tool`), reachable through the existing `hq_discover` and `hq_call` gateway so it adds nothing to the
  phone's prompt. `HostBackend` gets a `browser` method the way it got `desk_mod`. A strict-isolated
  helper sees only HQ's session MCP, so adding the tool there is how Claude Code, Codex and the rest all
  get it with no per-agent work.

The Chromium Seatbelt question from section 1 matters here: if Chromium cannot start inside the helper
sandbox, the runner must be an HQ-owned process outside it (like the terminals host, which runs with
`--allow-unsandboxed`), and the safety rests on the runner's own rules rather than on a sandbox around
the agent. That is acceptable, because the agent never gets a shell inside the runner; it gets typed
actions. The design below assumes this and does not depend on the answer.

## 6. Signing in without a secret ever reaching a model

The failure to design against is specific. Claude Code will not type a credential, even into a local
test app. The fix is not to persuade it; it is to make sure it never has anything to type. The agent
asks for a **profile**, and the runner does the rest. Five rules hold everywhere:

1. The model supplies names, never values. A call says `profile: "admin-test"`; nothing it can send
   is a secret, and nothing it can receive is one.
2. Test accounts only. A profile is a dedicated test user on a staging or local target. No real account,
   no the owner's own browser profile, no "Sign in with Google" against a real Google login (Google blocks
   automated sign-in anyway). Real accounts stay out of scope, by rule.
3. A profile is pinned to origins. Injection happens only while the page's origin is on the profile's
   list, checked at the moment of the fill, so a redirect to another site gets nothing.
4. Secrets live at rest only in the owner store: `~/.hq/browser/` (already inside `DENIED_HOME_DIRS`, so
   no sandboxed helper can read it), file contents encrypted with a key held in the macOS Keychain, the
   Keychain entry readable by the signed app and host only.
5. Creating or changing a profile is something the owner does in the app, never from chat. Identity is not
   model-writable, and neither is credential material.

Ways to get logged in, from safest to least safe. Use the first one that works for each target.

| Tier | How | Secret exists where | Use when |
|---|---|---|---|
| T0 | **No login.** Run the target in test mode with a seeded user and a sign-in route that exists only on loopback | Nowhere | HQ's own apps and anything the owner's helpers build; the best option and the one to push for |
| T1 | **Mint a session.** The runner holds a test-only service credential, calls the app's auth API for the test user (for a Supabase or Vercel app, the admin or password grant), and writes the resulting cookies and local storage straight into the lane's context. The page never shows a login form | Owner store, runner memory | apps with an API sign-in; fast and keeps the login form out of every recording |
| T2 | **Sign in once.** The owner signs in personally in a visible window ("Sign in once for admin-test"), the runner saves cookies, local storage and IndexedDB (Playwright's storage state also carries passkey sessions), encrypted. Needs Re-sign-in when it expires, which HQ raises as a Needs you item | Encrypted file, Keychain key | Flows with a captcha or a provider T1 cannot reach |
| T3 | **Fill by reference.** `fill` takes `secret: "admin-test.password"`; the runner types the value. TOTP codes are computed in the runner from a stored seed, locally. Passkeys use a virtual authenticator for the app under test | Owner store | A form login that cannot be bypassed. The only tier that puts a secret in a page's DOM, so it has the extra rules below |

**Where a secret could still leak, and the guard for each.** This is the part that decides whether the
design is honest.

- *The recording.* A Playwright trace, a video and an HAR file all capture request bodies, typed text
  and the screen. A sign-in recorded naively is a password in a file. So authentication runs in a
  **dark phase**: tracing and video are off and the HAR is not kept until the lane is signed in, then
  recording starts. Typed secret fields are masked in the live tile too.
- *The page itself.* Supabase and similar libraries keep the access token in `localStorage`, readable by
  any script. So agents get **no raw `evaluate`** (no arbitrary JavaScript in the page) by default.
  They get typed actions only: open, snapshot, click, fill, select, press, wait, expect, screenshot.
  Raw script is a separate action that needs an owner card showing the code, as `my_tool` does.
- *The snapshot an agent reads.* The accessibility snapshot masks password fields and anything the
  runner knows is secret; it also passes through a redactor for token-shaped strings.
- *Everything saved.* Before a run's artifacts are stored, the runner scans every byte stream (trace,
  video metadata, snapshots, console, logs, the run note) for each secret value it holds, plus its
  base64 and URL-encoded forms. A hit fails the run closed and deletes the artifact. This is a general
  net behind the specific guards.
- *The model's own context.* The run note, task comments and chat lines are built from the runner's
  structured result, which has no secret fields, the same approach as `host_run`'s approved-arguments
  digest.
- *A hostile page.* Page text is untrusted. Every snapshot, console line and page title the tool returns
  counts as untrusted content for governance, the way `web_fetch` does (add the tool to
  `UNTRUSTED_SOURCE_TOOLS`). A session that has read page text then loses secret-file reads and
  bash network, as designed. Since the agent holds no secrets, the damage a hostile page could do is
  limited to steering it, and the runner's origin allowlist blocks the worst of that.

**Approval.** One owner card the first time a task uses a profile in a run: "Test as admin-test on
staging.example.com, 6 lanes, read and write". After that, no cards inside the run. The card is the
allowance, as with `pr_merge`. Which task or helper may use which profile is recorded and shown.

**Guard test, written first.** The same pattern as `adoption_stays_local.rs`: run a full sign-in and
test run with a canary string as the secret and a scripted model that tries every route to get it (ask
for the field value, read the snapshot, read the console, open storage, ask for the trace). Fail if the
canary appears in any tool result, log line, database row, vault note or artifact. This test is the
definition of done for the login design, and it runs in CI with no Mac.

Open risk I cannot close from here: whether Claude Code, calling an HQ tool on a page that visibly shows
a password box, still declines to operate it. The design makes it unnecessary for the agent to touch
the box (T0 to T2), so the likely answer is that it is fine, but this is a Mac test, not an assumption.

## 7. Burst, recording, playback and cross-agent review

**A run, and its lanes.** A run is one goal against one target. It has lanes, each an isolated
browser context with its own profile and its own agent. One Chromium process serves the run. The number
of lanes is chosen from free memory at start (a measured budget per lane, section 2 suggests around
100 MB trivial and more for real pages), and the rest queue. The real obstacle to a burst is not memory,
it is **shared data**: six agents creating the same record in one staging database will collide. So a
lane gets its own test user, and a target that supports it gets a reset or namespace call. A target that
cannot isolate its data runs fewer lanes. Say so on the run card instead of letting tests flake.

**Recording, three layers, one for each reader.**
- *For agents, text.* The trace (action list, accessibility snapshots, console, network, failed
  assertion) is what a reviewing agent reads. Models read this cheaply and reliably; reading video
  frames costs far more and finds less. Pixels are for people, text is for agents.
- *For the owner, video and live tiles.* One video per lane, skimmable, plus the live wall.
- *For replay, the trace viewer.* Step through, with DOM before and after each action. I would not add
  rrweb: it records DOM changes but overlaps the trace and would be a second thing to keep.

Artifacts live on the Mac under `~/.hq/browser/runs/<id>/` (large, local). The vault gets one run note,
`Notebooks/Projects/<repo>/E2E/<run-id>.md`, in plain words: what was tried, per-lane result, the
failing step, links to task, pull request, helper and topic, and the artifact path. Typed links in the
note (`- tested: [[task]]`) put the run into the entity graph with no new table, using the existing
concept-page relation grammar. Retention follows the prune pattern: keep every failure and the last
N passes, drop the rest.

**Cross-agent review.** The agent that drove a lane is never the one that judges it. A reviewer helper
(a different agent or model, as `helper_reviewer.rs` and `second_opinion.rs` already do for task
verification) gets the trace and the written goal, not the driver's account of what happened, and
returns pass, fail or unsure with the step it relied on. For a finding raised by an exploratory run, a
second lane first tries to reproduce it from the minimized script; a finding that does not reproduce is
dropped, which kills most invented bugs.

## 8. Deterministic and non-deterministic testing

Two lanes, with a bridge between them.

**Deterministic lane.** Playwright specs checked into each repo under `tests/e2e/`. They run locally
through the runner and in the repo's CI against the pull request's preview, with the same spec files.
Retry once with a trace; a test that still fails is a failure and a flaky one is fixed or quarantined by
a person's decision, never skipped to get green (the repo's rule, which also means Playwright's healer
agent may propose a patch but its "skip this test" move is not allowed).

**Exploratory lane (non-deterministic).** An agent gets a goal, a persona, and a budget in steps,
minutes and money, and works through accessibility snapshots rather than a script. What keeps this
useful instead of noisy:

- *Oracles that are not opinions.* Invariants checked after every step: no console error, no failed
  request that was not expected, no unhandled rejection, no accessibility violation of the severe kind,
  no secret on the page, a response-time budget. A finding needs one of these or a goal assertion.
- *Exploration produces tests.* When a finding survives reproduction, the runner emits its minimized
  step list as a draft deterministic spec. Once a person or the reviewer accepts it, it joins the
  suite. Non-determinism is used to find things, and then it is frozen.
- *Pressure profiles.* The same goal run as "poor phone": 360 by 640, slow CPU, throttled or dropped
  network, English only. Most of the useful non-deterministic bugs for the owner's users are here.

Playwright's planner, generator and healer are instruction files plus MCP tools. They can be adopted as
skills for HQ helpers, pointing at the `e2e` tool instead of Playwright's own MCP, so the secret rules
above still apply. Point, don't add: take their prompts, not their server.

## 9. Delivery pipeline and the graph

The factory, with the new stage marked:

```
Topic or chat ask -> task -> helper or HQ Coder (worktree) -> PR -> CI
  -> task verification (evidence the worker cannot write)
  -> PROVE: e2e run on the PR build, recorded, reviewed by another agent     <- new
  -> pr_merge (one card) -> signed release -> one-tap update
  -> OBSERVE: the same deterministic suite, read-only, against the live site <- new, later
```

- **Evidence.** `docs/TASK_VERIFICATION.md` already completes tasks from evidence the agent could not have
  written (a merged PR with green checks, a content hash, a page that answers). An `e2e_run` becomes one
  more evidence kind: the runner, not the helper, produced it, and the verdict binds the trace hash, so
  a helper cannot claim a pass. A UI task could require it for tier 1 and tier 2 verification.
- **Graph.** The run note links to task, PR, topic and helper, so the Topic page, which is already the join
  key for chat, notes and helpers, also shows its test runs. A failed run becomes a Needs you item with
  the failing step and a link to the trace, under the nudge budget and push policy that exist.
- **The same suite three times.** Locally while a helper builds, in CI on the PR, against production after
  a release. One spec, three places, which is what makes the recording comparable over time.

## 10. Decision two: native or web view

What the window is today: one Tauri window with a bundled terminals UI (about 4,600 lines of TypeScript),
plus three child web views (Chat, Needs you, Notes) that show HQ's web app through a loopback proxy. On
The owner's Mac the web app comes from the phone hub, so the Mac shows what the phone serves.

**What "native" could mean, and what each costs.**

| Option | What it is | Cost | Verdict |
|---|---|---|---|
| A | Swift (AppKit or SwiftUI) rewrite of chat, vault, settings | A new language and toolchain in a Rust repo; a third UI codebase; terminals still need an engine | No |
| B | Rust GUI toolkit (for example Iced, Slint, GPUI) | Same third codebase, plus a young toolkit; accessibility and IME are the usual weak spots | No |
| C | Keep web views; fix the real friction at the shell level | Days to a couple of weeks; no new codebase | **Yes** |
| D | Make one web view instead of three, hosting terminals and HQ's routes together | One to two weeks plus a refactor of the web app's routes into something importable; version-skew care if bundled | Only if measurement shows the three-view pain is real |

**Why not A or B, in the order that matters to the owner.**
- *The terminals are not native either.* They are xterm.js in a web view. The engine study (December 7)
  rejected libghostty-vt for now because its Rust binding needs Zig and clones sources at build time. So
  the "no web view at all" outcome costs a native terminal renderer on top of the three screens.
- *The maintenance multiplier.* HQ ships many UI pull requests a day, each already touching web and Android.
  A native Mac client makes every chat or vault feature three pieces of work. The chat alone carries
  cards, Topics, From chips, Undo, the HQ saved line, quick replies, files, tool pictures; the notes
  carry sheet, slides and document views. My estimate for a faithful Mac rebuild of the three screens is
  25,000 to 40,000 lines and months of threads, not measured, and then it has to keep pace.
- *Performance is not the bottleneck I can see.* The measured complaints so far are different: the
  December 2 stale service worker (the window showed old web code), the hub round trip over the bridge,
  and the Mac's three web views each holding their own memory (not measured). None is fixed by
  AppKit. What I could not measure is typing latency and scroll in a long chat inside WKWebView on the
  Mac; that is the one number that could change this verdict, so it is the first Mac check.
- *Agents gain nothing from native.* They never see the window. What helps agents is a single, queryable
  model of what is running: spaces, panes, helpers, job panes, test lanes, desk agents, and which Topic
  each belongs to. That is the host and database, which the app already feeds through `desktop.look`,
  `host_overview` and the presence notes, and which PR 1086 extends to reading and typing into the
  terminals through `mac:desk`.

**What native would honestly buy, so the owner can weigh it:** better text-input feel (IME, spellcheck, the
Services menu), VoiceOver, an offline cache that survives the hub being down, and no web-cache staleness.
Option D plus bundling the web build would solve the last two; the first two are WKWebView's strengths
already. I would revisit if the Mac measurements show a real feel problem.

### The front office and back office switcher

Cheap, valuable and independent of the native question.

- **Front office:** the one main chat, Notes and vault, Topics, Needs you, Settings cards. Where the owner
  talks to HQ and reads what it knows.
- **Back office:** Terminals (spaces and agents), Helpers, the Browser wall and test runs, Tasks, and one
  fleet board that lists every agent and job on every connected host (own-terminal agents, helpers, job
  panes, test lanes) with state and elapsed time.
- **The switcher** is two segments at the top of the sidebar plus a key (Cmd Backtick). Each office
  remembers where the owner was. A Needs you count shows in both. Almost all of it is re-grouping the
  sidebar sections that exist (HQ's places, Spaces, Agents, Helpers).
- **The join is the Topic.** A Topic page, in either office, shows its chat tail, its notes, its tasks,
  its helper and desk panes and its test runs. Clicking a pane from a Topic switches office and focuses
  it. This is what makes it one flow instead of two apps in a window, and it uses the graph and Topic
  data that already exist.
- **Fleet board for agents.** Extend `desktop.look` and `host_overview` so one call returns the same
  fleet that the board draws. Then the owner's phone, HQ's chat and any helper see the same picture.

## 11. Ranked plan, costs and risks

Estimates are mine, in days of agent-thread work with the owner's checks, not measured.

| Stage | What | Estimate | Stop and look when |
|---|---|---|---|
| 0 | **Prove value with no new HQ code.** Install Playwright on the Mac, a helper writes and runs three deterministic specs against HQ's own web app (send a chat message, open a note, open a settings card) through `host_run background`. Run the Mac measurements below | 2 to 3 days | Specs pass and catch something real, or we learn why not. Also shows exactly where Claude Code gets stuck on login |
| 1 | **The runner and the tool.** `browser.*` host methods, pinned Chromium, profiles store with Keychain key, tiers T0 to T3, dark phase, no raw `evaluate`, origin allowlist, the canary guard test, owner card, run note and `e2e_run` evidence | 2 to 3 weeks | Canary test green; one real app login at tier T1 works end to end |
| 2 | **Switcher and Browser wall.** Front and back office in the shell, live tiles, Take over, Pop out, trace viewer window, fleet board | 1 to 2 weeks | the owner uses it for a day on the Mac |
| 3 | **Burst and review.** Lanes by memory budget, per-lane test users, cross-agent reviewer, CI parity on PR previews, evidence wired into verification | 2 weeks | Six lanes run in parallel on the Mac with no data collisions |
| 4 | **Exploratory lane.** Persona runs, oracles, reproduce-then-freeze into specs, poor-phone profile, WebKit lane | 2 weeks | First reproduced finding becomes a spec |
| 5 | **Optional.** Ladybird smoke lane, WKWebView tests of the shell, a single-web-view shell, bundled web build | as needed | Only on measured need |

**Cost of running.** Almost all of it is the Mac's memory and a few hundred MB of browser on disk;
model spend is small if agents read traces as text and run exploratory lanes with a budget. Video is
the big file: keep it short, drop passing runs' video after a week.

**Risks, most serious first.**
1. A secret leaks through an artifact or the page. Mitigated by tiers, dark phase, no raw script, the
   scan, and the canary test. The residual risk is a login library or target we did not think of; the
   scan and the "test accounts only" rule keep the damage small.
2. Chromium will not start inside the helper sandbox. Fallback in section 5, which changes what carries
   the safety (the runner's rules instead of a sandbox) but not the design.
3. Burst runs collide on shared data and produce flaky failures that teach nobody anything. Mitigation:
   per-lane users and honest lane limits.
4. The reversal of an earlier decision. Browser and computer-use automation sit on the retired list in
   the root `CLAUDE.md` ("do not reintroduce"). This is a different thing (a test runner for the owner's own
   apps, not an agent browsing the web or driving the owner's browser), but it should be a deliberate, written
   exception: a line in the retired list saying the E2E lane is allowed and its boundaries. I could not
   find the original reason for the retirement in the repository history, so I do not know what
   failure it was guarding against; the owner may remember.
5. Test-run noise reaching the owner. Pass quietly, fail once, and keep to the nudge budget.
6. Scope. "Test everything with agents" is a shiny goal; the first value is three flows that matter.

## 12. What must be tested on the owner's Mac

In order; each is short.
1. Typing latency and scroll in a long chat inside the desktop's web view, against the same chat in
   Safari. This is the number that could reopen decision two.
2. Memory of the app's four web views at idle and after a day.
3. Playwright installs and runs Chromium headed and headless from a plain terminal, then from a pane
   the host started, then under the helper sandbox. Note exactly which one fails.
4. Per-lane memory and open time with 1, 4, 8 and 16 lanes on a real HQ page, not a trivial one.
5. Playwright WebKit launches; a packet capture of a whole run shows no traffic except the target.
6. Keychain: an item readable by the signed app and host but not by another process, and what happens with
   an unsigned dev build.
7. A real Claude Code helper, through HQ's session MCP, calls a login tool on a page with a visible
   password box and carries on without refusing.
8. Optional, half a day: Ladybird's alpha from ladybird.org, its `WebDriver` binary, one script that opens
   HQ's web app, signs in at tier T1 and takes a screenshot. Record what breaks.
9. Optional: `tauri-plugin-webdriver` against a debug build of the app on macOS.

## 13. Decisions for the owner

1. **First targets.** Which two or three flows cost the most if they break (an app sign-up or payment,
   HQ's own chat send, something else)? That sets the first specs.
2. **The exception to the retired list.** OK to allow a test-runner lane for your own apps, written into
   `CLAUDE.md` with these limits (test accounts only, origin-pinned, no real browser profile)?
3. **The dependence.** OK with Playwright and a pinned Chromium as the engine, with a packet capture first
   and the swap-out path kept open?
4. **Native.** Agree to keep the web views, do the front and back office switcher through Topics, and
   revisit only if the Mac typing and memory numbers say otherwise?

If the answers are yes, stage 0 can start at once and needs no new HQ code.

## 14. Decisions taken (2026-12-08)

The owner said yes to the four decisions above, and to starting this lane now alongside the own-engine track in
`docs/plans/agent-engine-pure-rust.md`. The exception to the retired list is written into the root
`CLAUDE.md`; its limits are the ones in sections 6 and 11: the owner's own apps only, test accounts only, profiles
pinned to origins, never the real browser profile. Stage 0 and stage 1 are the next work in this
repository.
