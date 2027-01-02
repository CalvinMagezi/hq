---
audience: owner
order: 30
summary: "The Mac app: HQ's chat, Needs you and notes, your own terminals, pairing and helpers in one window."
updated: 2026-12-08
---

# The desktop app

AgentHQ for the Mac is one window for everything HQ does on a laptop: HQ's chat, Needs you and your
notes and topics, your own terminals (the first stage of leaving third-party terminal managers, with
nothing sent anywhere), the coding helpers on this computer, and the pairing that links it to your
phone. It is a small Tauri 2 app. It starts and stops the local host, shows the QR code that pairs a
phone or another computer, takes the six digits the other device shows, and lists and revokes paired
devices. While it is on, its bridge also offers this laptop's coding-agent host to the phone and
reaches the phone's web app (`apps/hq-web`), so when a phone is the hub the chat you see is the phone's.

Threat model, listeners and the web view's limits: [security/DESKTOP.md](security/DESKTOP.md).
Pairing itself: [PAIRING.md](PAIRING.md).

## What it does

| Screen | What you can do |
|---|---|
| This computer | What HQ is doing on this computer, in one card: working, ready, slow to start, stopped (with what the log says), locked after too many starts, or waiting on a held port. Start, Open HQ, Stop (a red confirmation when helpers are working, a green one otherwise) and Restart for a slow start. A switch that starts HQ when the app opens, the `hq` program in use with **Change…** (a file panel, or a pasted path), and the log of the last run with Copy details. A locked host is cleared with **Allow helpers again**, which runs `hq host unlock`. |
| Devices | Switch the app on for paired devices, show a pairing code (QR and the `hqpair://` link), type the six digits the other device shows, list paired devices, revoke one. While the app is on it also lists what it shares with paired devices and the forwards it opened, with "running elsewhere" for a forward whose port another process already holds. |
| Helpers | The coding helpers on this computer, the ones waiting for you first, with a count on the tab. Each helper has its own page (see "Helpers"). The app posts no macOS notice for an HQ helper: the owner hears from HQ, not from helpers. (The agents in your own terminals are a different thing; see "Terminals".) |

The app is one window, named AgentHQ in the Dock, Finder and title bar. The left column is always
there and is the only navigation: HQ's web app shows no rail or bottom bar of its own inside the window
(the shell hides them, `ONE_NAVIGATION_SCRIPT` in `crates/hq-desktop/src/window.rs`; the page's own
header, with Search, the balance and the gear that leads to Settings, stays). A signal bar runs across the
top of the window: how many helpers are working, how many things wait for you (click it for the Inbox) and the
clock (click it for While you were away). The left column, the spine, has three parts:

| Part | What it holds |
|---|---|
| HQ | HQ's own row at the top: the conversation with HQ (the web app's `/chat`; Option Cmd 0 goes there and back) |
| Floors | your folders (Cmd N opens one), the helpers working in them, and the helpers HQ opened on this computer |
| Rooms | Inbox (`/inbox`, Option Cmd 3), Map, Screens (`/screen`, Option Cmd 4: see and use your computers' screens), Tasks (`/tasks`), Vault (`/notes`, Option Cmd 1), Test lab and Building (the control page described above) |

Inbox carries a small number when things wait for you. The room you are in has its icon in two tones.
Choosing a place covers the right-hand part of the window with it; choosing a space, an agent or a terminal
key brings the terminals back. Behind the scenes they are three web views in the one window, each with the
limits it had as a window of its own (`docs/security/DESKTOP.md`, section 11). The web app opens `/`,
`/chat`, `/tasks`, `/settings/devices`, `/helpers/<id>` and `/inbox/<id>` and nothing else.

**Map** is a room drawn by the Terminals page itself: every agent in your terminals
and every helper HQ started, in one list. Rows are grouped Needs you, Working, Finished its turn, Idle and
Ended (empty groups are left out), those waiting or working the longest first. Each row says who started it
(a helper: Started by HQ, by another coding session, from a Claude connector; a terminal: its space), what
it was started for when that was said, its folder, and how long it has been in that state, in words and not
colour alone. Clicking a row goes to the terminal, or opens the helper's live view where Take over lives.
With nothing running it says so calmly. It reads only what the terminal host already reports, so HQ's task
list (who works on which task) stays in Tasks.

**While you were away** (the shift report) is a stage view drawn by the Terminals page (not a sidebar room) that summarizes what
finished, failed or waited while you were away, along with what the helpers spent when known. It opens automatically
once when the window returns to the front after 30 minutes or more away, or at any time via Shift Cmd Y or
by clicking the clock in the signal bar. Open jumps to a helper's local pane (or Map if it ran elsewhere),
Answer opens the Inbox, and Esc or Cmd Esc leaves the view.

**Test lab** is a room drawn by the Terminals page. A browser lane is one file,
`~/.hq/desktop/lanes/<id>.json`, which whatever runs the lane writes atomically (write a temporary file, rename
it over) and keeps for a day after it ends. Fields: `engine` (`ekyuma` or `chromium`), `title`, `target` (an
origin), `state` (`starting`, `running`, `waiting`, `passed`, `failed`, `stopped`), `step`, `steps_done`,
`steps_total`, `started_at` and `ended_at` (unix seconds), `started_by` (`hq`, `helper:<name>` or `owner`),
`trace` and `frame` (absolute paths) and `pane` (the terminal or helper that drives it). The shell reads the
folder on every look (`crates/hq-desktop/src/terminals/lanes.rs`), treating every field as untrusted: text is
cut to length, `target` keeps only scheme, host and port, a file that is too large, a link or not JSON is
skipped, and the file name is the lane's id. The panel lists the lanes (waiting for you first, then running,
then a failure, then the rest) with their engine, target, step, progress, who started them and a Copy trace
path button; a lane with a `pane` opens that terminal or helper. Frames are not drawn yet. With no lane the
panel lists the terminals and helpers on this Mac whose title or starter names Playwright, Cypress, Selenium,
Puppeteer, e2e or Ekyuma, says plainly that this is a guess from words and not a test result, and offers
**Ask HQ to run them** (copies the request and opens Chat) and **Open a terminal**. Closing the window leaves the app
running (your phone's link and your shells stay up); the Dock icon brings the window back.
On the first start after the rename, Claude Desktop entries that point at the old `HQ.app` path are
rewritten to the new one (a dated `.bak` copy is kept) and the Helpers tab says which.
Windows is covered in its own section below. Linux is not built.

Nothing starts by itself. Opening the app starts no host, opens no network port and writes
nothing but its own folder (`~/.hq/desktop`). The host starts when you press Start (or when you turned on "Start the
host when this app opens"); the pairing endpoint opens when you press Switch on; the app's local
web address opens when you press Open HQ. The app never registers a login item, and it stops the
host it started when it quits (Cmd-Q, closing the window or a plain kill). A host it did not start (one you run in a terminal, or a service)
is shown as "Running elsewhere" and cannot be stopped from the app.

### Keeping the Mac reachable

A Mac that sleeps answers nobody, so after a power cut it can stay out of reach until someone
touches it. Under **This computer**:

- **Keep this Mac reachable** (on unless you switch it off). While AgentHQ is open the Mac does not
  sleep when idle: always on the charger, and on battery down to the level in the list beside the
  switch (30% unless you change it). Below that it sleeps, so a long cut cannot drain it flat. Closing
  the lid still sleeps it.
- **Wake when the charger is back**. **Set up…** asks for your Mac password in macOS's own dialog,
  once, and runs `pmset -a acwake 1 disablesleep 0`: wake when the power source changes, and allow
  sleep again if something had switched it off altogether. A Mac without `acwake` only gets the
  second part.

The first needs AgentHQ to be open (closing its window is fine, quitting it is not). The second
stays set. A Mac that did shut down still waits at its login screen.

## Terminals

The terminals are the first view of the window: your own shells, for the work that does not run through HQ: a column of **Spaces** (one
folder each, with a coloured dot, the git branch and how far it is from its upstream, like `↓29` or
`↑1`), tabs across the top, panes you can split, and an **Agents** list under the spaces that groups
agents as Needs you, Working and Idle with how long each has been in that state. The app finds an agent (Claude Code, Codex, OpenCode and the other kinds HQ has state rules for) by looking at the processes under each pane's shell, then has the host read that pane's screen with the agent's rules; a space with several agents says which is which. The status line at the top
right says how many are working and shows the clock. **Window, Terminals** (Shift Cmd T) brings the
terminals back in front of an HQ view.

**New helper.** Pressing Cmd T or clicking `+` on any floor row opens the New helper dialog over the stage. It lists the coding agents installed on this computer (from `crates/hq-desktop/src/helpers.rs`), takes the job text, and prefills an editable `hq/<slug>` branch name. Submitting validates the branch name, creates a local git worktree from the floor's current HEAD under `<repo>/../.hq-desks/<repo-name>/<branch>` (refusing if that folder already exists), and opens a new tab in that worktree running the chosen agent with the job text passed directly in `argv` with no shell interpolation. Everything stays local to this computer with no call to the HQ server.

**Notices.** When an agent in one of your terminals stops to ask you something, or finishes after at
least fifteen seconds of work, and you are not looking at that pane, macOS shows a notice ("Claude
needs you", "in hq"). It names the agent and the space, never anything the agent printed, is posted as HQ
itself (HQ's name and icon, listed under System Settings, Notifications; the first start asks once
for permission, and "Don't allow" is respected) and goes nowhere else. Only a bare binary from
`cargo run`, or a notice macOS refuses, falls back to `osascript`, which can only show as Script Editor. The same pane is not announced
twice within thirty seconds. It keeps working with the window closed.

Several at once are one notice: news waits four seconds for company, so four agents that stop together read
"4 agents need you" ("Claude in hq, Codex in api and 2 more"), and needing you and finishing are said apart.
A click shows the pane (the first one, for a group). A notice for a question you then answer, or open,
is taken off the screen, and a group stays while anyone in it still waits. Everything is stacked together
in Notification Center. The Dock icon shows how many of your terminals wait for you, plus what waits in HQ's Needs you (the web app leads its page title with it, "(3) Chat · HQ", and the app reads that while the HQ page is open), whatever the choice
below. On This computer, Notices chooses how much to hear (needs me or finished, only when an agent needs
me, or none) and whether it makes a sound; the choice is `~/.hq/desktop/notices.json`. When macOS has not
been answered or says no, the same place says so and, for a refusal, opens System Settings.

**What waits in HQ.** When HQ's window is not the one in front and something holds work up (a tool call HQ asked about, a request from a connection, a helper's question, a sign-in), the same kind of notice says so: the kind of ask and its risk ("Delete a task", "Needs your OK, High risk"), never the request itself, a path or any words from a model. It is said once, three or more at once are one line with a count, and it goes away when you answer anywhere. A click opens it. It follows the same Notices choice (a "none" turns it off too).

A small request carries **Allow** and **Decline** on the notice itself (macOS shows them on hover, or always if HQ's notices are set to Alerts in System Settings). One that HQ will only let you turn down from here carries Decline alone, and the rest you answer in HQ. Allow asks for the Mac to be unlocked. HQ checks every answer again when it arrives.

While something waits, the menu bar shows **HQ** and how many. Its menu lists them in the same general words, opens any one, shows the desk bar, and has a switch, off to begin with, that brings the desk bar up by itself when something new arrives. The bar that comes up this way does not take the keyboard from what you are typing in.

**With HQ on your phone**, all of the above comes from the phone's HQ. This Mac uses the sign-in you gave the window, keeps it in memory only, and listens to the phone's HQ for changes, so the notice arrives in seconds with HQ's window closed. After the app is restarted it loads the HQ page out of sight to pick the sign-in up again; if you were signed out, sign in once in the window. Quitting the app ends all of it.

**HQ can check in and drive.** Ask HQ "what are my terminals doing" or "tell the one in hq to run the tests": HQ sees every pane's state and the end of its screen and, after the usual card, types into it (`docs/AGENT_HOST.md`, "The desktop app's terminals as a host"). It cannot start, stop or remove a terminal, and a lockdown stops its typing.

**Allowance in the signal bar.** When the focused terminal runs Claude Code, Codex, Copilot, Antigravity or Cursor, the signal bar shows what that agent's plan has used: the five-hour and weekly windows for Claude Code and Codex, the month for Copilot, whatever the plan exposes. Green is under 80 percent, amber from 80, red from 95; hover for the plan, each window and when it resets. An agent with no reader (OpenCode, Gemini CLI, a plain shell) shows nothing, and an allowance that cannot be read says so instead of showing zero. The terminal host on this computer reads the agent's own login (the same readers as `hq quota`, `docs/LANE_QUOTAS.md`) and asks only that agent's own provider; the window asks at most every two minutes for the focused agent, and HQ is not involved. A Claude Code started with its own `CLAUDE_CONFIG_DIR` shows the default login's numbers.

**Left waiting.** A notice is for when you are at the Mac. If an agent in your terminals has stopped to ask you something and
been left for ten minutes, HQ also raises one item in Needs you ("Claude in app has waited 12 min for you"), so a question
waiting at the Mac is not lost while you are away. HQ asks the Mac's host every few minutes what the terminals show
(`desktop.look`, without terminal titles); the item names the agent kind, the space and the computer, never what the agent
printed, and is shown on your own devices only. It is a quiet Fyi item, not a counted decision, and it shares the daily
budget of HQ's own nudges (three), so on a busy day it can be dropped. It leaves by itself when the agent moves on or the
terminal closes, even if you dismissed it, so the next wait is raised again. It needs the desktop app running (an old or
missing note changes nothing) and a Mac host with this build.

| Key | Does |
|---|---|
| Cmd T | A new terminal (tab) in this space |
| Cmd 1 to 9 | The first to the eighth terminal of this space; 9 is the last. Always, whatever the window is showing |
| Shift Cmd A | Ask HQ about the focused terminal: a panel on the right sends your question with what the terminal shows, and HQ answers there. Nothing is typed into the terminal |
| Shift Cmd R, Alt Cmd R | Rename the terminal, or the space (also a double-click on its name). Empty goes back to the automatic name |
| Option Cmd 1, 2, 3, 4 | Vault, HQ, Inbox, Screens |
| Option Cmd 0 | Go to HQ, or back to where you were |
| Shift Cmd Y | Open While you were away (also clicking the clock in the signal bar). Esc or Cmd Esc leaves it |
| Option Space | Show or hide the desk bar from any app: a small panel with the oldest request waiting for you (Enter takes the safe answer, Decline), and a box that sends a message to HQ's chat. Tab moves to the box, Esc or a click outside hides it. Also App menu, Show desk bar. See "The desk bar" in `docs/security/DESKTOP.md` |
| Option Shift Space | Open the talk window from any app, to speak with HQ (`docs/LIVE_TALK.md`). The microphone stays off until you press Start. Also App menu, Talk with HQ |
| Cmd Esc | Step out of the terminal you are in to HQ; whatever runs there keeps running. Plain Esc always goes to the terminal |
| Cmd N | A new space: type a folder (`~` works, Tab completes), Enter |
| Cmd B | While you write a note: bold. Everywhere else: fold the sidebar to a column of icons, or open it again. Dragging its right edge also resizes it (double-click the edge for the usual width); the width is remembered |
| Cmd D, Shift Cmd D | Split right, split down |
| Alt Cmd arrows | Up and down change space, left and right change pane |
| Ctrl Cmd arrows | Move the focused pane one place that way: it trades places with the pane there, the layout keeps its shape and the shells keep running. At the edge nothing happens |
| Shift Cmd Enter | Take the focused pane out of a split into a terminal of its own, right after this one |
| Alt Cmd Enter | Combine this terminal into the one before it (the one after, for the first), side by side. Right-click a terminal in the strip to pick the other one, or stacked instead |
| Alt Shift Cmd `[` and `]` | Move this terminal one place left or right in the strip (dragging a tab does the same) |
| Shift Cmd `[` and `]` | The previous and next terminal |
| Cmd and left or right arrow, Cmd Backspace | Inside a terminal: start of the line, end of the line, delete to the start of the line (what Terminal and Ghostty do) |
| Option and left or right arrow, Cmd K | Inside a terminal: back or forward one word (`ESC b`, `ESC f`, which zsh and Claude Code both take), and clear the terminal's scrollback (`terminals/keys.ts`). Cmd K on any other page is search |
| Cmd F, Cmd G, Shift Cmd G | Inside a terminal: find in its scrollback (a bar in the pane's top right), next match, previous match. Escape closes the bar |
| Cmd click on a web address | Opens it in the browser. Only http and https; the app checks the text again (`terminals/links.rs`) because it came from a program's output |
| Cmd End, Cmd Home | Inside a terminal: scroll to the newest output, or to the oldest. A terminal scrolled up also shows a small "Newest" button in its corner |
| Cmd +, Cmd -, Cmd 0 | Text size of every terminal: larger, smaller, back to normal. It is remembered, and is added to the size a desktop mod sets |
| Right-click in a terminal | A short menu: Copy (when text is selected), Select all, Find, Clear scrollback, then Split right, Split down, Move left, right, up or down (only where another pane is), and Move to its own terminal when the terminal is split. Paste is Cmd V |
| Right-click a terminal in the strip | Rename, Move left or right, Combine with another terminal (side by side or stacked), Close. Combining puts every pane of this terminal into the other and keeps the shells running; a space left empty goes away |
| Cmd W | Close this pane, which closes its tab and then its space when it was the last one |

Cmd W closes the pane while the terminals are showing, and the HQ view otherwise. With the desk bar in front it
puts the bar away, and with the window minimized it does nothing. A key that acts on a web page (new note, new chat, Cmd K, Cmd R)
goes to the page in front, or brings its page there first; it never acts on one you cannot see. Every key lives in the menu bar (`crates/hq-desktop/src/terminals/menu.rs`),
so a key is changed in one place.

Closing a pane that runs an agent opens the **End the helper** dialog first, keeping the agent alive until you confirm. The dialog looks at the helper's git folder (`git status` and `git diff --numstat`) and lists up to six uncommitted tracked or untracked files with their added and removed line counts (plus a count of any remaining files, or a note when the folder is clean or cannot be read), so you can see what stays on disk before stopping the agent.

Every pane is a login shell (`$SHELL -l`, so your profile runs) in the pane's folder, kept by a
**host of its own** (`hq host serve --dir ~/.hq/desktop/terminals --allow-unsandboxed`) that the app
starts on first use and never stops. Closing the window, or quitting the app, leaves every shell and
every agent running; opening the window again paints each pane as it is now, with up to 5,000 rows of
what scrolled off. The shells run without the helper sandbox: they are yours, like a Terminal window,
and the host that runs HQ's helpers is a different one with its sandbox untouched. After a reboot the
shells are gone and each pane starts a fresh one in its folder.

**Voice.** The voice input in Claude Code (`/voice`, then hold Space) works in a pane once macOS lets
AgentHQ use the microphone; it asks the first time. A pane that was already running when the app was
updated may still be refused, because its host was started by the older app: restart the Mac, or stop
the Terminals host, and open the pane again. The app is signed ad hoc, so macOS may ask again after an
update.

The layout is `~/.hq/desktop/terminals.json` (owner-only, written whole and swapped into place). A file
that cannot be read is set aside as `terminals.json.bad` and the window starts empty. The window talks to
the host through `agent.attach` (`docs/AGENT_HOST.md`, "Attaching a window"); xterm.js (MIT, no network, no
telemetry) draws the screen, with its WebGL renderer, which the strict CSP requires. Output reaches the page in joined bursts (`terminals/batch.rs`: a typed key's echo is never held, a flood goes out about every 8 ms), the last eight terminals you left stay attached out of sight so Cmd 1 to 9 is instant (one that is sent more than 4 MB while out of sight stops listening, and is painted from the host's copy when you come back: a build log in a background tab no longer costs a core), and the window draws your layout before the host answers.

### Helpers in the sidebar

Under Agents, a Helpers section lists the helpers HQ runs on this computer (the machine's own host,
`~/.hq/run/host`, not the terminals' host), grouped by who started them: "Started by HQ" (its chat, a question put to it, its own task work), "Started by
another coding session" (over MCP), "Started from a Claude connector", or under the name of the helper that
started it. Nobody starts a helper by hand any more, so no group says "you". The note about who started a
helper is kept by the host (`meta` on `agent.spawn`), written with the start; a helper nobody described shows
under "Unknown starter".

When two or more agents (in your terminals or HQ's helpers) stand in the same folder and at least one is
working, the space for that folder gets a small amber "2 agents" tag (an amber ring on the folded rail), and
its tooltip names them. It is only a hint; two agents in one folder is often on purpose.

Click a helper to watch its terminal. The view opens over the stage at the size the helper has (the app
attaches without a size, so it never resizes someone else's terminal) and takes no typing: keys are dropped
in the page and refused again in the app (`AppError::ReadOnly`). **Take over** attaches again at the size of
the box, from then on typing goes to the helper (HQ may still send it input too), and Close ends the view while
the helper keeps working. Helper panes are the ids `h:<name>` in the same terminal commands, so no new
command or permission was added.

To try the window in an ordinary browser, without the app: build the page with `bun run build:ui` in
`apps/desktop`, bundle `ui/dev/terminals-http.ts` over `ui/dist/terminals.js`, and run
`cargo run -p hq-desktop --example terminals_bridge -- <ui/dist copy> <port>`. It is a real host with real
shells behind a loopback server and a throwaway folder.

To compare terminals on heavy output, run `scripts/terminal-bench.sh` in each (HQ's Terminals, Ghostty and so on) and compare the three lines it prints. If a flood outruns the page (xterm.js throws away what it has queued past 50 MB), the pane stops feeding xterm at 12 MB, waits for it to catch up and repaints from the host's own copy of the pane.

### Agents that know about each other

Every few seconds the app writes one small note per space under `~/.hq/desktop/presence/<space>.json`: the space's
folder, and for each pane its folder, the agent found in it (Claude Code, Codex and so on), whether it is working,
waiting for you or idle, and for how long. Each terminal also gets `HQ_PANE` (its own name) and `HQ_PRESENCE_DIR`.
An agent that runs `hq space` sees who else is working in its space and where, and a one-line reminder that agents in
one space share its folder and branch. `hq space --json` prints the same for a script. The note never leaves the
computer, holds only what the sidebar already shows, and carries each terminal's own title as plain data. Without the
app running the note goes stale and `hq space` says so.

HQ reads the same notes through this computer's host (`desktop.look`, read-only, without the titles), so `host_overview`
can answer "what is my Mac doing?" from the phone: each space, the agent in each pane, and whether it works, waits for
you or sits idle.

For Claude Code there is an opt-in switch, **This computer, Agents know about each other**. It adds three hooks to
`~/.claude/settings.json` (or `$CLAUDE_CONFIG_DIR/settings.json`): a session that starts beside other agents is told who
they are (`hq space hook session-start`), and every write is noted (`post-edit`) so an agent about to edit a file another
agent wrote in the last ten minutes gets a heads-up (`pre-edit`). The hooks only inform, they never refuse a tool, and
any problem is silence. The first change keeps the file as it was beside it (`settings.json.hq-backup`); a file that does
not parse is left alone; turning the switch off removes exactly these entries. The app never changes that file except
when you press the switch.

### Mods

A desktop mod is one small JSON file in `~/.hq/desktop/mods/` that changes this window: its colors
and terminal font size, and buttons (each with an optional key such as Shift Cmd U) that type one
command into one of your terminals when you press them. The format is in
[DESKTOP_MODS.md](DESKTOP_MODS.md).

A new file shows a box at the top of the sidebar that says, in plain sentences, everything the mod
does, with **Turn on** and **Not now**; nothing applies before you press Turn on. The window looks at
the folder every second or two, so a saved change shows at once. A change to colors or names applies
straight away; a new or changed command asks again ("Evening changed a command") and the mod is off
until you answer. A file that is not a mod is named with its first problem. When two mods are on, the
one turned on last paints the colors, and a key the first already took stays with the first. With the
sidebar folded the boxes and buttons are hidden, and the keys still work.

HQ can change your window from chat with the `desktop_mod` tool: it writes one mod through the Mac's host (`desktop.mod_put`) after you approve a card that says in plain sentences what the file does and shows the whole file. HQ can undo it, turn it off or remove it without asking. If the Mac is off, nothing is written and HQ says so; ask again when it is on.

### Where the window was

`~/.hq/desktop/window.json` keeps the window's last ordinary frame, whether it was full screen or
zoomed, and which page covered the stage. The window opens there again; a frame whose title bar is on
no attached screen opens in the middle of the main screen instead. A first start, with no terminal
yet, still opens on This computer.

## The phone as the hub

When HQ lives on a paired phone, the laptop's config (`~/.hq/config.yaml`) says so with the
services and forwards from [PAIRING.md](PAIRING.md#services-and-forwards-by-hand):

```yaml
bridge:
  services:
    gate: 127.0.0.1:7747            # this laptop's host gate, offered to the phone
  forwards:
    - peer: <phone id>
      service: web                  # the phone's web app
      listen: 127.0.0.1:47480
```

The app reads that config and changes three things:

- **The bridge serves and forwards.** Switching on starts the bridge with the configured services
  and opens the configured forwards, using the same code as `hq bridge serve`
  (`hq_bridge::services_from_config` and `start_forwards`). A forward whose port is already taken
  (for example by a `hq bridge serve` on this machine) does not stop the bridge; the Devices
  screen shows it as "running elsewhere". A service that leads to HQ's own web port is refused.
  Switching off closes the forwards the app opened.
- **The HQ window shows the phone.** With a forward to the `web` service, **Open HQ** proxies to
  that forward's loopback address instead of this machine's own web server. The proxy still adds no
  credential and the app puts no token in the window's address: sign in once in the window, which
  keeps the sign-in per address.
- **The Host button starts only the coding agents.** A config that offers a `gate` service and has
  a `web` forward counts as serving a hub, so the button runs `hq host serve` instead of
  `hq start all` (HQ itself is on the phone). The app tells the host is up by connecting to its
  control socket (`host.sock` in the host directory, `HQ_HOST_DIR` or `~/.hq/run/host`) rather
  than asking `/health`, which `hq host serve` does not have. Without a hub the button runs
  `hq start all` as before.

## Opening your phone's HQ for the first time

Once this laptop is paired with the phone, **Open HQ** shows the phone's HQ: your vault, chats, tasks
and inbox, the same as on the phone. The first time, the window asks you to sign in, because the app
never copies a credential into it. Sign in once with a code from the phone:

1. On the phone, open HQ, then **Settings**, **Devices**, and press **Sign in another device**.
2. In the laptop's window, type the code it shows into the **Use code** box (or paste the login link
   into the box under it) and press the button next to it.

The window stays signed in after that. A code works once and expires within minutes; the phone's
Devices list shows the laptop afterwards, and signing it out there takes its access away. Without the
app, the same steps work in a browser at the forward's address, which keeps its own sign-in:
`hq bridge serve` prints it as `Forwarding 127.0.0.1:<port> to web on <phone id>`.

## Pairing a device

1. Devices, **Switch on**, then **Show pairing code**.
2. On the other device, scan the QR code (the camera opens the app, because the code is a link),
   or run `hq bridge join` and paste the link. It shows six digits.
3. Type those digits in the app and press **Pair**. The device is paired only if they match. A
   typo gets two more tries; the third wrong try declines the device. There is no "yes" button
   and the app never shows the expected digits.
4. The device appears under Paired devices. **Revoke** (press twice) takes it off the list and
   closes every connection it has open, at once.

A code works once and expires after ten minutes. Showing a new one replaces the old one. Switching
the app on opens one UDP port (47475 by default) on every interface, and each code opens a second,
temporary one. Only devices you paired get past the handshake. Do not run `hq bridge serve` while
the app is switched on: both would use the same key.

Devices on the same network pair directly. The relay setting defaults to `none`; a phone on mobile
data needs a relay (`relay` in settings: `default` for n0's public relays, which are for development
and testing only, or a relay URL you run).

## Sharing this computer's model

The Devices screen has a **Share this computer's model** switch, off by default. On, the app's bridge
offers this Mac's Ollama (`127.0.0.1:11434`, or `bridge.share_model.to` in the config) as the `llm`
service to the devices pairing set up as this Mac's hubs, and to no other paired device. Off, the
service is refused as if it did not exist and the streams a hub has open to it end at once, with no
restart of the bridge, so the phone's web app and the gate stay connected.

Next to the switch the app lists Ollama's models (marking those without tool calls, which HQ's tools
need) and warns when the chosen model's context is below 32,768 tokens: HQ's chat prompt is about
26,000 tokens and Ollama cuts a longer prompt without an error. The context is known only once the
model is loaded; until then the app says what to check. The model list is read when the tab opens and
on **Check again**, not on the three-second refresh, because asking Ollama about every model takes a
moment. On a Mac whose bridge is `hq bridge serve` (a launchd service) rather than the app, the same
service comes from `bridge.share_model` in `~/.hq/config.yaml` ([PAIRING.md](PAIRING.md)).
Either way the hub is told: turning the switch on or off, or picking another model, reaches each hub
within a few seconds, and the phone then uses the model with no setting of its own.


## Helpers

The Helpers tab lists the nine coding helpers, the two general helpers and Claude Desktop, with each one's version and
what it needs from you. Nothing runs until you press **Check this computer** once. A check reads the version from the
program's package file when there is one, and otherwise runs the program's version line once, closed off, with no
network and a two-second limit. Two checks run at a time and each answer is remembered by the program's path, size and
modified time; **Check all again** forgets them. Where a platform has no sandbox the version stays unknown and nothing is
run. A program in a folder others can write to is shown as "Program not found" and is never run.

A helper's page has:

- **Connected to HQ**: Connect and Remove the connection write what `hq mcp install` and `hq mcp remove` write for that
  helper. Remove offers **Undo** for ten minutes, restoring the files byte for byte if nothing else changed them. For a
  paired hub, Claude Code and Claude Desktop also list each hub (what `hq claude add` writes).
- **Try it**: starts the helper through HQ's host in one fixed folder (`~/.hq/desktop/try-it`, emptied before and after),
  sends it no prompt, and stops it. A question on its screen is never answered for it, except the folder-trust question
  for Antigravity. A general helper asks you first, and Try it is off while helpers are stopped.
- **Sign in**: keeps the helper open for up to ten minutes. The link is read from its screen inside the app and never
  reaches the page. **Copy sign-in link** copies it; **Open the sign-in page** opens it only when it is `https` and on
  that helper's own sign-in site.
- The install line for helpers that have one. HQ Hub never runs an installer.

Claude Desktop is told to start `hq`, so the app needs that program's absolute path: the one the Start button uses (see
"Finding `hq`" below). Removing a paired device removes its entries in Claude first, and says so if one could not be
taken out.

## Settings

`~/.hq/desktop/settings.json`, owner-only, created when you first save a setting. Unknown keys are
refused.

| Key | Default | Meaning |
|---|---|---|
| `start_host_on_launch` | `false` | Start the host when the app opens |
| `keep_reachable` | `true` | Hold off idle sleep while the app is open. Written only when off |
| `reach_floor_percent` | `30` | Battery level at which that stops: `10`, `20`, `30` or `50` |
| `proxy_port` | `47474` | The app's local web address, `http://127.0.0.1:<port>`. Fixed, because HQ's web app keeps its sign-in per address |
| `bridge_port` | `47475` | UDP port of the pairing endpoint. Fixed, because a paired device stores the address it paired at |
| `relay` | `none` | `none`, `default` or an `https://` relay URL |
| `device_name` | the host name | What this Mac is called to the devices it pairs with |
| `hq_path` | unset | The `hq` program to run. Unset: see "Finding `hq`". **Change…** sets it |
| `look_for_helper_updates`, `try_it_dir`, `usual_start_secs`, `recent_start_secs`, `connection_sheet_day`, `bundle_rename_handled` | see below | Written by the app, kept when the window saves the rest |
| `share_model` | `false` | Lend this Mac's model to its hubs ("Share this computer's model" on the Devices screen) |
| `shared_model` | unset | The model hubs are told to use. Unset: the first one Ollama lists |

The app-written keys hold what it learned: the usual start time (the median of the last five starts) and whether the rename was handled. Port, relay, name and `hq_path` changes apply the next time the app opens. The host's own output goes to
`~/.hq/desktop/host.log` (owner-only). The app reads the same `~/.hq/config.yaml` as `hq`.

## Links that open the app

The installed app answers the `hq://` scheme, so another program on the Mac can open it, for
example `open hq://chat`.

| Link | Opens |
|------|-------|
| `hq://chat`, `hq://chat/<id>` | The chat |
| `hq://inbox`, `hq://inbox/<id>` | The inbox, or one item |
| `hq://tasks`, `hq://tasks/<id>`, `hq://tasks/away` | Tasks, one task, or "While you were away" |
| `hq://helpers`, `hq://helpers/<id>` | Helpers, or one helper |
| `hq://web/board`, `hq://web/timeline`, `hq://web/usage` | The task board, the timeline, spending |
| `hq://settings/devices`, `hq://settings/reminders` | Devices, reminders |
| `hq://notes` | The Vault |
| `hq://notes/<path>.md` | One Vault note, by its path in the Vault with each part percent-encoded (`hq://notes/Projects/My%20note.md`) |
| `hq://notes/n/<id>` | One Vault note, by the id it carries |
| `hq://terminals/<pane>` | That terminal's space and tab |

These are the phone's own links, from the web app's route table (`apps/hq-web/src/lib/routes.ts`), so
a link copied on the phone lands on the same thing here (`hq://vault/...` works like `hq://notes/...`).
Any web page or program can send a link, so nothing else is accepted: no other query, no other page and
no action. An unknown link only brings the app forward. A link never starts the host or switches
pairing on. If the page cannot open (for example the phone is the hub and cannot be reached), the
Hub window shows why. macOS registers the scheme for a built `AgentHQ.app`, not for `tauri dev`.

## Finding `hq`

The app runs HQ's own `hq` program and looks for it when it opens, in this order:

1. The path in Settings (`hq_path`), or the one picked with Change… If that is wrong, the app says so and does not look elsewhere.
2. Next to the app, `~/bin`, `/usr/local/bin`, then each directory on the app's `PATH`.
3. Only when none of those has it: the `PATH` your login shell sets up (`$SHELL -ilc`, given five
   seconds). An app opened from the Dock gets only the system's short `PATH`, so an `hq` that a
   shell profile puts on your `PATH` is otherwise invisible to it.

A candidate counts only when `hq --version` answers `hq <version>` within five seconds: some systems
have an unrelated program called `hq`. When nothing is found, the This computer tab says so as soon as
the app opens and lists where it looked.

## Building it

The app is its own Cargo workspace (`apps/desktop/src-tauri`), not a member of the root one:
the web view needs system libraries the Linux CI job does not have, and `cargo test --workspace`
must stay fast. Everything that can be tested without a window is in the `hq-desktop` crate
(`crates/hq-desktop`, in the root workspace), whose tests run with the rest.

```bash
cd apps/desktop
bun install --frozen-lockfile
bun run typecheck
bun run build            # tauri build --bundles app; unsigned
```

The result is `target/release/bundle/macos/AgentHQ.app` under the Cargo target directory (set
`CARGO_TARGET_DIR` to share one with the main workspace). The Tauri CLI is the pinned npm
package, so there is nothing to `cargo install`. Build with `CARGO_PROFILE_DEV_DEBUG=0
CARGO_INCREMENTAL=0` on a tight disk, and delete the target directory when done.

To try it without bundling: `cd apps/desktop && bun run build:ui && cd src-tauri && cargo run`.

Tests:

```bash
cargo test -p hq-desktop                         # logic, proxy, pairing end to end, shell config guards
cd apps/desktop && bun run typecheck             # the control window's script
```

The pairing test pairs a joiner built the way `hq bridge join` is (its own bridge, the link, the
digits shown through a callback) with the app's host, connects by key, then revokes and checks
the open connection closes. One more test drives the real `hq bridge join` program; it needs a
built `hq` binary, so it is opt-in:

```bash
cargo build -p hq-cli
HQ_BRIDGE_BIN=target/debug/hq cargo test -p hq-desktop --test cli_join -- --ignored
```

## Windows

Status: in progress. The Windows build does not compile yet. The `Desktop app` workflow's
`windows-logic` job (clippy and tests for `hq-desktop`) and `windows-app` job (the shell, with a zip
and its SHA-256 as an artifact) are the checks. A failing compile step writes its compiler messages
as annotations and to the job summary, so they can be read on the run page.

| Part | On Windows |
|---|---|
| Free disk figure | Shown as not known |
| Which `hq` program the app runs | Refused unless it sits in Program Files or your own profile (no mode bits to read; the check is by folder). Any other folder is refused |
| Found programs for helpers | Looked up with `.exe`; a helper runs only from an owner folder, and nothing runs in a sandbox, so its version stays unknown |
| Terminal host | Refused with a message; the terminals need Mac or Linux for now. HQ itself runs in WSL2 (`docs/WINDOWS.md`) |
| Opening a sign-in page | Through the system's URL handler, with no shell; only `https` addresses on the helper's own site |
| Copying a sign-in link | Through `clip.exe` |
| Updates | Not on Windows. Update code is Unix-only (`hq-update`); the Windows installer is the way to update (`docs/WINDOWS.md`) |
| Keeping the computer awake, wake on charger | Mac only |
| Pairing and the window | Not checked yet on Windows |

The app is unsigned. The icon is a placeholder made from the 128 pixel PNG.

## Signing and the DMG

The **Desktop release** workflow (`.github/workflows/desktop-release.yml`, run by hand or by a
`desktop-v*` tag) makes `AgentHQ.dmg` in two jobs, split the way `release.yml` splits its own:

1. **Build** compiles `AgentHQ.app` unsigned. It runs the repository's build code (and every
   dependency's build script), so it has no environment and no secret.
2. **Sign** downloads that bundle and runs only `scripts/desktop/sign-macos.sh` on it, in the
   `desktop-release` environment that holds the Apple secrets. The certificate and the notary key
   never share a job with build code. For the same reason the app is not signed by `tauri build`,
   which would need the certificate in the build job. The job runs only for `main` or a
   `desktop-vX.Y.Z` tag, and before it touches a secret it checks the ref again and that the
   commit is on `main`, so a run dispatched from another branch or a tag on an unmerged commit
   never reaches the Apple secrets. The environment's own rule (main and `desktop-v*` tags only)
   is set in the repository settings; see `deploy/runner/RUNBOOK.md`.

What the script does depends on which secrets the environment has:

| Secrets | Result |
|---|---|
| None | Signed ad hoc. Opens on the machine that has it; Gatekeeper refuses it once downloaded. For testing only |
| `APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD` (and optionally `APPLE_SIGNING_IDENTITY`) | Developer ID signature with the hardened runtime and a secure timestamp, on the app and on the DMG. Not notarized |
| The above plus `APPLE_API_ISSUER`, `APPLE_API_KEY` (key id) and `APPLE_API_KEY_P8` (the key's contents) | The app is notarized and stapled, then the DMG is signed, notarized and stapled, and `spctl` checks both |

`APPLE_CERTIFICATE` is the base64 of a Developer ID Application `.p12`. The script imports it into
a throwaway keychain that it deletes on exit, and restores the keychain search list. It needs no
entitlements: the app is not sandboxed and uses none of the JIT or library-validation exceptions.
If the sandbox is ever turned on, it needs only `com.apple.security.network.client` and `.server`.

To try the script locally on a built app: `bash scripts/desktop/sign-macos.sh
<target>/release/bundle/macos/AgentHQ.app /tmp/AgentHQ.dmg` (ad hoc unless the variables above are set).

The bundle identifier is `online.agenthq.desktop`. WebKit keeps the HQ window's sign-in per
identifier, so a build with the earlier placeholder (`dev.hq-oss.desktop`) asks you to sign in
once more.

## Updates

The Release (Mac) workflow (`release-mac.yml`, started after each Release publishes) builds separate
Apple Silicon and Intel bundles on macOS runners, signs
them ad hoc and packs them as `hq-desktop-<version>-darwin-<arch>.tar.gz`. Each build has its own
publish job, which runs with the release signing key. The jobs attach the app tarballs to the
versioned release and publish their signed descriptions on both the versioned release and
`channel-main`.

| Mac | Architecture | Description |
| --- | --- | --- |
| Apple Silicon, including apps running under Rosetta | `aarch64` | `desktop-channel.json` |
| Intel | `x86_64` | `desktop-channel-x86_64.json` |

Both descriptions use schema 1 and have a matching `.minisig`. Here is the Apple Silicon format.

```json
{
  "schema": 1, "version": "0.9.1-main.N", "tag": "v0.9.1-main.N", "git_sha": "<40 hex>",
  "seq": 1765170000, "issued_at": "2026-12-08T05:00:00Z",
  "app": { "name": "hq-desktop-0.9.1-main.N-darwin-aarch64.tar.gz", "url": "...", "sha256": "...", "size": 0 },
  "hq":  { "name": "hq-0.9.1-main.N-darwin-aarch64.tar.gz", "url": "...", "sha256": "...", "size": 0 }
}
```

The `hq` entry is copied from the signed `manifest-darwin-<arch>.json`, so one signature pins both
downloads. `seq` is the signing time and only rises, so the app refuses a replayed older description.
This is the same trust as the phone's `android-channel.json`; there is no second key and no Tauri
updater. Each architecture publishes independently. A build failure leaves that architecture's
channel where it was.

### In the app

`crates/hq-desktop/src/update/` reads that description 10 seconds after the app opens and then every
hour (30 minutes after a failure; Check for Updates in the app menu looks at once). When it names a
newer build, both tarballs are downloaded, checked against the signed hashes and unpacked in the
background. The updater checks that the names and the extracted Mach-O executables match the Mac's
native architecture. The CLI goes under `~/.hq/desktop/update/` and runs once with `--version` to
confirm the release. The app goes beside the live one as `AgentHQ.app.new.noindex` with a receipt
`AgentHQ.app.new.json`. Only then does the sidebar show **Update to main.N**. The updater checks
both staged executables again before replacing any live file or restarting any launchd job.

The tap:

1. If helpers are working in this Mac's host it says how many and asks once more (they resume after,
   but whatever they were in the middle of stops).
2. Each `hq` copy `install-hq.sh` keeps (`~/bin/hq`, `~/bin/hq-bridge`, `~/.local/bin/hq`, plus the
   program the app was pointed at) that is a plain file of yours is replaced with one rename, signed
   with this Mac's HQ identity first (`hq host sign`), the old one kept as `<file>.previous`. Links and
   root-owned files (`/usr/local/bin/hq`) are left alone.
3. The launchd jobs those copies run (`com.agent-hq.hq-all`, `com.agent-hq.bridge`, `com.hq.host`)
   are restarted with `launchctl kickstart -k` when they are loaded.
4. The bundle is swapped (the live one moved to `AgentHQ.app.old.noindex`, put back if the second
   rename fails), a small `sh` waits for the app to exit and `open`s it again, and the app quits the
   usual way.
5. The new app says **Updated to main.N** once and deletes the old bundle and the downloads.

**The terminal host moves with the app, and everything in it is resumed.** macOS keeps a running
program alive after its file is replaced, so left alone the terminals would stay on the old build. A
shell cannot move from one process to another, so the update moves the *conversation*, not the process
(`crates/hq-desktop/src/terminals/handover.rs`). The reopened app, at start and before any pane opens
(the panes wait behind a gate):

1. looks at each pane of the old host: which agent runs in it (Claude Code, Codex, OpenCode), its
   command line and the folder it is really in (not the one the pane started in), and saves that as
   `~/.hq/desktop/resume.json` (mode 0600, kept 15 minutes) before anything is ended;
2. sends SIGTERM to the old host, which saves its list of shells and ends them, and waits until it is gone
   (20 seconds; if it will not end, nothing was lost and the plan is dropped);
3. starts the host from the new `hq`, starts every remembered shell again (spaces, tabs and folders
   come back by name), and types each agent's resume line into its shell: `claude --continue`
   (`claude --resume` when several Claude panes share a folder, so each picks its own), `codex resume
   --last`, `opencode --continue`, with `cd '<folder>' &&` first when the agent was not in the folder
   its pane started in. Only the flags that decide how much Claude may do (`--dangerously-skip-permissions`,
   `--model`, `--permission-mode`) are kept; session ids and anything else are never retyped.

If the app is quit or crashes between 2 and 3, the next start finds the plan and finishes. A pane that
opens while the host is down (the old "host unreachable: No such file" error) starts the host again
itself and attaches. A turn in the middle of an answer is cut short, which is why the Update tap asks
once more when terminal agents or helpers are working: **Install when they finish** waits (the sidebar
says so, and a click stops the wait) and installs the first time nothing is working, looked at every 15
seconds; **Update now** goes ahead at once. The line the sidebar shows after the update says
how many terminals are back and how many agents resumed, and lists any that could not be.

#### Everything in step

Several things on one Mac can each be on a different build, and the sidebar says which. The app's
menu has **Versions on This Mac…**; the **Up to date** answer of Check for Updates opens it too, and
it opens by itself after an update. Each line is the app, each `hq` copy the update owns, the terminal
host, the helper host and the MCP connections, with a build and, when one is behind, what moves it:

| Piece | Moved by the Update tap | If it is behind |
|-------|-------------------------|-----------------|
| App, `hq`, bridge, `com.hq.host` service | yes (replaced, signed, restarted) | the next Update |
| Terminal host | yes, by the reopened app: shells come back, agents resume | the **Move it now** button |
| Helper host | yes (restarted, its helpers resume) | within a minute of having nothing open |
| `hq mcp-serve` held by Claude Code, Cursor and the like | no | when you restart that tool (the app never ends one: that would cut a live session's tools) |

After the tap the sidebar says what is left, in two kinds. A piece that **needs fixing** (an `hq` copy the
tap could not replace, a host that does not answer) shows in red as "· N to fix". A piece that **waits on
purpose** (a terminal host with terminals open, an MCP connection a tool is holding) shows in amber in the
list and as a quiet "· terminal host catches up later" in the sidebar: it is not a fault, and the line
says so in words. The hover text lists what was replaced and restarted.

Two buttons sit under the list when something is behind:

- **Move it now (the 5 open terminals come back)** on the terminal host: the same move the update makes,
  for a host that stayed on the old build. The first tap only arms it ("Move it now? Click again", for 8
  seconds); the second does it and says how many terminals are back and which agents resumed.
- **Ask HQ about this** copies the situation as a question (what is behind, what is open, "do not restart
  anything without asking me") and opens Chat; paste it there. Nothing is sent by the app itself.

Updates are off for a copy outside an Applications folder (a build run from `target/`) and when
`HQ_DESKTOP_NO_UPDATE` is set. A build from source is offered the release, which is how it gets onto
this path. Nothing leaves the Mac but the GETs to the release host.

## What a release still needs

1. A real icon (`src-tauri/icons` holds a placeholder).
2. The `hq` program inside the app (`bundle.externalBin`, one per target triple), so the app works
   with nothing installed. Today it finds an installed `hq`. The sign script already signs every
   extra program in `Contents/MacOS` before the bundle.
3. The Apple secrets in the `desktop-release` environment. Until they exist, notarization has not
   been run end to end.
4. Where the DMG is published. The workflow keeps it as a run artifact for now.
5. A stable signature for the app itself: it is signed ad hoc, so macOS may ask again for anything it
   was allowed before after an update. The `hq` copies are signed with the HQ identity.
6. The relay decision from the sprint plan: n0's public relays are for development and testing,
   so the default relay must be replaced before anyone outside the household installs it.
