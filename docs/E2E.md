---
audience: build
order: 33
summary: "Browser tests from chat: HQ, a helper or an outside agent tests one of your own web apps, signed in, and never sees a password."
updated: 2026-12-27
---

# Browser tests (`e2e` and `test_browser`)

HQ can test one of your own web apps in a browser, signed in, without its model ever holding a password.
So can a helper HQ started and an outside agent you gave a key to.
Design and reasons: `docs/plans/e2e-browser-testing-and-desktop.md` (the study) and
`docs/plans/agent-engine-pure-rust.md` (the engine).

## How a run goes

1. You ask HQ in the main chat, for example "test sending a chat message on localhost:3000".
2. HQ calls `e2e` with `action: start`. **One card** asks you: the app's origin, any other origins
   the browser may go to, the saved logins it may use, and the computer it runs on. After you
   approve, HQ opens pages, reads them and presses buttons without asking again for each step. For the next
   eight hours the same test, on the same addresses with the same logins, starts without a card. The yes is
   kept in memory: a restart or Stop everything ends it.
3. `sign_in` does the whole sign-in: HQ finds the form, types the login and says how it went.
4. HQ reads a page with `look` (roles, names and reference codes, not pixels) or sees it with
   `screenshot`, acts by those codes,
   and ends with `finish` (`passed`, `failed` or `stopped`).
5. The desktop app's Browser tests panel shows each lane while it runs (`~/.hq/desktop/lanes/<id>.json`)
   and for 24 hours after it ends. The run's event log (visited addresses with queries removed, no
   page text) is saved under `~/.hq/browser/runs/<id>/`.

## On the phone HQ lives on

HQ on a phone can run a test itself, with no computer on: ask for it "on this phone" (`host:
this-device`). The card says so, the saved logins never leave the phone, and Stop everything ends its
lanes.
If no computer is connected and none is named, HQ says this and asks you on a new card.

Only HQ's own engine (Ekyuma) runs there, so `engine chromium`, `device` and `phone` are refused, and a
page built by its own scripts needs `scripts: true`. `test_browser`, for helpers and outside agents,
still tests on your computers only. One thing differs from a computer: a lane is a process of the HQ
app, so it can read the files the app can read if a flaw in the engine let a page take it over.

## HQ tries what it changes

Testing does not wait to be asked for.

- **A helper** that changed files and calls `report_done` without `checked` (how it tried the change)
  is asked once, and the answer names the check that fits: the repository's own tests, the command
  itself, `test_browser` with `problems`, `audit`, `layout` and `speed` for a screen, `device_run` for
  iPhone or Windows, or plainly why it cannot be tried. What it says is kept as its own word. If it
  still says nothing, the report is marked untried: HQ is told so, and does not close such a helper as
  cleanly finished.
- **HQ's chat** is pointed at `e2e` or `device_run` when a message is about something working, and the
  Chrome tool says to use `e2e` for testing.
- **Saved walks** come back: `start` on an app that has one says which, to walk again with no model.

HQ does not check a helper's account of its testing.

## A page that is a file (`page`)

HQ's chat can try a page it has just written, with no server and no address:
`e2e` with `action: "page"`, `path` (the .html file, or the folder with its `index.html`) and `steps`
in the words of the section below. It runs in the same sealed lane as `web_check`, on the machine HQ
runs on, a phone included: the page has no network and no saved login, and nothing is changed. Only
the page and the files it names are read.

Every test asks you first, on a card that names the file. A yes is for that one test: it is not
remembered, and a folder you allowed for the chat or a charter does not cover it. `path` is also
judged like a read of that file, so a file outside the folders HQ uses on its own is said on the same
card, and a secret file is refused. Helpers and outside agents do not have it: they use `test_browser`, or their
repository's own tests.

## HQ's own coder looks at its pages (`web_check`)

The coder HQ runs itself (`harness: "hq-edge"`), on a phone as anywhere else, can open a page from its
checkout and try it before it publishes: fill a field, press a button, say what should be on screen,
and hear about script errors and broken requests. Steps use the words of Ekyuma's check files
(`click`, `fill`, `expect_text`, `expect_no_problems` and so on).

The lane is sealed. The checkout's files are handed to the engine as the answers to its requests, so
there is no server, no open port, no name lookup and no network, and no saved login can be named. It
cannot reach anything the coder could not already read, so it asks you nothing. It is a tool of that
coder only: chat, helpers and outside agents use `e2e` and `test_browser`.

It works for pages that run as they are in the repository. A page that needs a build step (JSX,
TypeScript, Sass) cannot be tried this way, and neither can a server's side of a form or an API. A
file asked for with a query is found only when the query is written in the site's files. Code:
`crates/hq-tools/src/e2e/checkout/`.

## Journeys: a tester that acts like a person

A plain test checks the steps somebody already thought of. A journey gives the tester a goal and lets
it find its own way, then HQ says where the app got in the way. Ask in the main chat, for example
"walk this on a phone over 3g as a first-time user: stop HQ buzzing my phone at night".

- `start` takes `goal` and `done_when`: words the app shows only once the goal is met, or a path like
  `/inbox`. A journey with a saved login runs on Ekyuma, one without on Chromium, unless `engine` says otherwise
  (on a phone, on Ekyuma). The tester is told to
  act only on what is on screen.
- At `finish`, HQ reads the last page itself. What the tester claims does not decide the outcome:
  words still sitting in a field do not count, and a check that was already true at the start fails.
  `note` carries where the tester got stuck.
- HQ counts friction from what it saw, not from what it was told: a press that changed nothing
  readable, one that showed nothing for more than three seconds, something that could not be pressed, a page reached only by typing its address, a step
  back, a page that did not load or answered an error, a failed sign-in, a walk that looked done and
  was not, or was done and did not look it.
- A walk that met its goal keeps its path, by each control's role and name. Later, `start` with
  `journey` and then `replay` walks it again with no model, and says which friction was seen again,
  which is gone and where the path broke. Walk a fault twice before filing it, and replay after the
  fix to prove it.
- Journeys are files in `~/.hq/journeys/` where HQ runs, readable by the owner only. `list` shows
  them. A helper or an outside agent can walk the owner's journeys and cannot change their goal or
  check. Text typed on the way is kept in the file, so use test accounts and made-up data.

Telling "nothing changed" needs the computer's host program to be as new as this feature. An older
one still walks, and leaves that one signal out. A canvas, a picture or a colour that changes without
any change to names or states reads as nothing: check the `screenshot` before filing it.

## Testing a whole app with several agents

Ask in the main chat, for example "test this app thoroughly at http://localhost:3000". HQ makes one
shared test (`app_test`): the app split into areas, and one list of what was found. It starts no
tester and opens no browser by itself. HQ's chat starts coding helpers the usual way, and HQ gives
you one sentence to paste into ChatGPT, Claude or any other agent connected to your HQ.

Each tester calls `next` and does what it is told:

- **Explore** one area with `test_browser` (HQ's own chat uses `e2e`), including what a careless or
  unlucky person does, and file each fault with its steps.
- **Repeat** a fault another tester filed, in a new browser. A lone tester repeats its own.
- **Wait or stop** when nothing is left for it, since others may still file faults to try.

HQ folds the same fault filed twice into one, and asks a tester before filing one that looks like
another. When every area is over and every fault has had a second try, or nobody has called for two
hours, HQ saves the report under `Notebooks/Projects/App tests/` and raises one item on your own
devices. It separates faults a second tester repeated from those seen once. "Repeated" is a tester's
word: HQ does not check the fault itself, and two agents on the same connection count as one tester.
The report is text agents wrote from what pages showed, so HQ treats it as untrusted.

Each tester's browser still asks you as it always does (the table under "Who can run one"): testers
of one kind on one computer share a yes, and ChatGPT asks separately from your helpers. To end a
test early, say "stop the app test".

## A phone screen, and pictures

`start` takes `device: phone`: a small Android phone's size, touch, pixel ratio and user agent, from
Playwright's own list. It runs on Chromium, and the card says so. A host too old for it says to update
rather than testing at desktop size. That is still a browser on the computer. For a real phone, name one in `phone`
("On a real Android phone" below).

`screenshot` hands the tester a picture of the page to look at (`reference` scrolls to an element first,
on Chromium). It works on both engines, and a saved login is kept out of it:

- **Chromium** paints grey over password boxes and over fields and text that show a login, then checks
  that nothing new showed one while the picture was taken. It does not read what a page draws itself: a
  canvas, an image, a stylesheet's own words or a closed shadow root.
- **Ekyuma** draws saved logins as dots, and takes no picture while one shows somewhere it cannot
  cover.

Pictures are kept as other browser screenshots are: owner-only, under `~/.hq/browser/shots`, removed
after six hours. Looking at one taints the chat, like reading the page.

## Recording a run and playing it again

`start` with `record: true` keeps what the pages were answered. Later, `start` with `play: "<that run's
lane id>"` (and the same target, logins and `scripts`) runs it again with no network: nothing is looked up
or fetched, so it costs no data, works when the app's server is down, and shows the same pages while you
fix how they are read. `list` shows the recordings kept.

- Only HQ's own engine records and plays, so such a run is `ekyuma` even with a login, and has no phone
  screen. Only your own chat can ask: `test_browser` refuses both words.
- The card says which it is. A yes for a plain run does not cover a recorded one.
- A recording is in `~/.hq/browser/runs/<lane>/tape.jsonl` on the computer that ran it, readable by you
  alone, and removed after 7 days. It holds no saved login and no cookie value, but it does hold what the
  pages showed, and any token a server put in an answer. Treat it as you would the account.
- Requests are matched by method and address, in order, not by what they send. A WebSocket is not
  recorded, so a played run of a live page stops at the point it would have listened.

## Trying paths side by side

`fork` copies a run as it stands, page, half-filled form and sign-in included, into one or more
branches. Every later action takes `branch`, so a tester can try "pay now" and "cancel" from the same
screen without starting again. `finish` with a `branch` ends only that branch; without one it ends the
run and every branch.

- Ekyuma only, on a computer or phone running Linux or Android. A Mac answers that it cannot.
- A branch is the same visitor to the app: what one sends is really sent. Eight branches at a time.
- Not with `data_limit_kb`, and not in a recording, which holds the run's own requests only.
- Both your own chat and `test_browser` can branch.
- On a shared run, only the agent with the wheel can fork, act in a branch or close one. Watchers can
  look at a branch.

## Uploading a test file

`start` with `uploads` gives the run up to five small files, 64 KB in all, to put into the app's upload
forms. Each has a plain `name` and either `text` or `base64`. A `.png` or `.pdf` name alone is a tiny
sample picture or one page PDF. Then `act` with `{type: attach, reference, files: [names]}` puts them
into a file box, and pressing the form's button sends them.

- The tester writes the files. HQ reads none from a disk or the vault for this, so a run can send an
  app only what its tester could have typed into it.
- A file can go to the run's own addresses and nowhere else. The owner's card names the files, and a
  yes to a run without them does not cover one with them.
- Ekyuma only. An app that reads a file before sending it (a preview, a resize, an upload of the bare
  file to a storage address) does not work yet.
- Both your own chat and `test_browser` can upload.

## Checking a page, and running a test again

An Ekyuma run answers more than what is on the page. These work in `e2e` and `test_browser`:

| Action | What it says |
|---|---|
| `audit` | The page's accessibility faults: a control with no name, a picture with no words, and the like |
| `layout` (`widths`) | What is wrong with where things sit at up to 3 window widths, 390 and 1280 by default |
| `layout_diff` | After a change, what is now different or broken since the last `layout` |
| `speed` (`url`, `width`) | How much the page weighs and how long it takes on a poor connection, and what changed since the last `speed` of the run. It loads the page again |
| `save_check` (`name`, `expect`, `keep`, `skip`, `since`) | What the run did, written as a check file, with made-up words for what was typed. `keep` words are written as they are, so give only test data |
| `check` (`check`) | Runs a check file in a fresh browser and says which step failed and why |

A check file is run by the computer's host, not trusted: whatever it says about `base`, `allow`,
`allow_private`, `scripts` or `max_requests`, it reaches only the addresses on the run's card, with
the run's scripts setting. **It has no saved logins**, so a file with `sign_in` or `fill_secret` is
refused: a check that guesses passwords could tell the right one from what gets blanked. To repeat a
signed-in walk use `journey` and `replay`, or run the saved file yourself with `ekyuma check` and a
test account.

One check runs at a time on a lane, for at most 45 seconds. It is a browser of its own, so it does not
share the run's pages or sign-in, and it is not counted in the run's data or data limit. On a shared
run, watchers may `audit`; the rest need the wheel.

A computer needs an updated host program for these.

## Keeping a download or a page

`start` with `keep_files: true` lets a run keep what the app hands it. The card says so, and a yes to a
run without it does not cover one with it. Then:

- A reply lists `downloads` when the app hands over a file. `download` with that `file` number keeps it.
- `pdf` keeps the page as a PDF, for a receipt or a confirmation. It is a picture of the page on A4
  sheets, with no text to select, and saved logins are covered as in a screenshot.

Both are saved in your vault under `Exports/Downloads/<month>` and shown as a card in chat. They are
recorded as imported, so reading one counts as reading outside text. HQ picks the folder and the ending,
and unpacks or runs nothing. A run keeps up to 5 MB of downloads in all. Only your own chat can do this,
on Ekyuma.

## A bad connection and a weak phone

For apps used where data is slow, costly or gone. The card says what a run will do. A host too old for
it says to update rather than testing under good conditions.

- `start` with `network`: `online`, `3g` (400 ms round trip, 400 kbit/s down, 200 up), `2g` (800 ms,
  100 down, 50 up), `flaky` (3g speed, and every fourth request is dropped), `lossy` (`ekyuma` only: 3g
  speed, and every fourth answer is lost after the server has the request, which is how an order gets
  placed twice) or `offline`. The speeds are chosen to be plainly bad; they are not measurements of any
  carrier. `ekyuma` counts the waiting on the page's own clock, so timeouts fire without a real wait.
- The `network` action changes it during the run, so a tester can load an app, cut the connection,
  use it, and bring the connection back. A run not started with `network` cannot change it. Start on
  `online` when the app has to load before it is cut off.
- A network run lets the app's service worker run, so an app built to work offline can open with no
  connection. Its requests are held to the run's addresses like any other. Other runs block service
  workers, as before.
- `data_limit_kb` says how much data the run may use. Replies carry `data_kb`, what has been sent and
  received so far, so the difference between two replies is what a screen cost. A run over its limit
  is marked `over_data_limit` and cannot finish as passed. Chromium here keeps no HTTP cache, so every
  load counts as a first visit and a repeat visit reads higher than on a real phone. `ekyuma` keeps
  what a server says may be used again, within one run. What a service worker keeps and answers from is
  not counted again.
- On an `ekyuma` run, `usage` says what the run cost (data, requests, reuses, the heaviest addresses)
  and `problems` says what broke: console errors, uncaught errors, and requests that failed.
- On an `ekyuma` run, `look` takes `find` (only the lines holding some text) and `from` (read on where a
  long reply was cut). A `confirm` or `prompt` is answered no, unless that `act` passes
  `accept_dialogs`; the reply lists what was shown in `dialogs`.
- On an `ekyuma` run, pressing a hidden or covered control is refused as `blocked`, as in a real
  browser. `force` on `act` presses it anyway. Page scripts run in the owner's time zone when one is set.
- A connection that fails during `sign_in` answers `connection_failed`, and the login is not counted
  as refused.
- `device: weak_phone` is a 360 by 800 screen with the processor slowed six times.

A page still loading after 45 s on a slow link answers `too_slow`; it goes on loading, so wait and
look again.

## Testing a staging site

Once, for a site with a sign-in:

1. In Settings, Lockbox, add a website login with the test account's name and password, and list every
   address that login is for: `https://staging.example.com`, and the sign-in site if it is a separate one.
2. Switch it on.

Then ask HQ to test it, or ask HQ to have a helper test it. You approve one card, and the tester signs in
and carries on. If a site and its sign-in page are on different addresses, both are on the card.

`sign_in` works on both engines. A run with a login uses Ekyuma, HQ's own engine, and its page scripts
run unless the call says `scripts: false`. Ekyuma loads only from the addresses on the card. So if your app
needs files or a sign-in service from another address, list that address in `allow`, or ask for
`engine: chromium`, which may load such parts from other public addresses (`services`). A run as a phone
(`device`, `phone`) still uses Chromium, and so does one that asks for `services: true`.
`sign_in` answers with one word:

| Outcome | What it means |
|---|---|
| `signed_in` | the form is gone and the app is there |
| `refused` | the site did not take the login; after three times it is not tried again in that run |
| `needs_code` | the site wants a one-time code, which the tester asks you for |
| `robot_check` | the site wants proof that a person is there; a test browser cannot give it |

It handles an email and a password on one page, on two pages one after the other, and a form that opens
from a "Log in" link. It does not press "Continue with Google" and the like: a test account with its own
password is the way in.

## Who can run one

| Tester | Tool | How often you are asked |
|---|---|---|
| HQ, in your own chat | `e2e` | once in eight hours for the same test |
| a helper HQ started | `test_browser` | once a day for the same test, for all helpers of that kind on that computer |
| an outside agent with its own key | `test_browser` | once a day for the same test |

A helper that has to wait for your answer is told when it comes, and carries on by itself. Each tester
sees and uses only the browsers it started. HQ's own chat sees them all and can stop them, and Stop
everything ends every one.

`test_browser` picks the engine as `e2e` does: HQ's own light engine, unless the run is as a phone, asks
for `services: true`, or is a journey or a poor-connection test with no login, which use a real browser
that starts empty. The tester can ask for either with `engine`. On Ekyuma the page's scripts run, there
is no phone screen and nothing loads from addresses off the card, and the card names the engine. A yes
for one engine does not cover the other. Neither is your
own Chrome, which stays closed to helpers unless you lend them a site (`helper_browser`), and closed to
outside agents.

## From ChatGPT or Claude

An agent that already reaches HQ through a connection needs nothing new installed or reconnected, as long
as the connection was allowed as **Everything** or **Working helper**. Read only, Tasks only and Notes and
tasks do not have `test_browser`: disconnect such a connection and connect it again with Working helper.

Ask it, for example: "Using HQ's `test_browser`, test https://staging.example.com: open each page, try the
forms, and tell me what is broken. Use Ekyuma."

| It does this without asking you | It waits for your yes |
|---|---|
| Sees the names of saved logins and lists its own runs | Starting a test: the card names the agent, the computer, every address and every login |
| Inside a run you allowed: opens, reads, pictures, clicks, fills, changes the connection, finishes | The same test on new addresses, with another login, on the other engine or on another computer |
|  | The same test again the next day |

It never types a password itself, never reaches your own Chrome, and cannot record runs.

## Several agents on one run

Whoever started a run can let another agent into the same browser: the same page, the same sign-in.

1. The starter calls `share` with the `lane` and a `role`: `watch` (read only), `drive` (read, and act
   when handed the wheel) or `take_over` (hold the wheel on arrival). HQ answers with an invite, good
   once and for 30 minutes.
2. The starter passes the lane, the computer and the invite to the other agent.
3. That agent calls `test_browser` with `join`. **One card** asks you, naming both agents, the
   addresses, the logins and what the newcomer may do. It is not covered by a yes to start the same
   test, and it covers only that run.

Then:

- **One agent has the wheel.** It alone can open, act, sign in, wait or change the network. The others
  can `look`, take a `screenshot` and read `log`, `problems` and `usage`. They get `not_your_turn`
  for anything that would change the page.
- `pass` with `to` (a name from `who`) hands the wheel on. The starter can take it back with `pass`
  and no name, at any time.
- `who` lists who is on the run, who has the wheel, and every change to the page under the name that
  made it. Names and steps only: never typed text or page text. `finish` returns the same record and
  keeps it as `who.json` beside the run's log.
- `leave` steps off. The starter can remove another with `who`. A starter who has passed the wheel and
  then leaves hands the run over: the other agent owns it and finishes it.
- After somebody else has read the page, your next `changes` returns the whole page, so nothing is
  missed.

A run holds four agents. These are not shared: a run that records or plays a recording, one signed in
with a login kept on the computer (use a Lockbox login), and one on a real phone. A run on the phone
HQ lives on cannot be joined. The computer's host program must be new enough, or HQ says to update.

## On a real Android phone

The same test can run in a browser on a phone that is plugged into the computer, with `phone` set to the
phone's name (`list` shows the ones that are ready). Signing in, the address list, the scrubbing and the card
are the same, since the driver and every rule stay on the computer. The card names the phone too.

Once per phone:

1. Install **Chrome Dev** from the Play Store. Leave it signed out and use it for nothing else. Chrome Canary
   and Chromium work as well. It has to be version 154 or newer.
2. Switch USB debugging on, plug the phone in and accept the computer.

Unlock the phone before a run.

**Why not your own Chrome.** Whatever is connected to a browser's debugging port reaches everything in that
browser: each open tab, its cookies and its saved sign-ins. A private tab opened there does not change what the
connection can see. So HQ never connects to `com.android.chrome`, and no argument makes it. Android keeps one
app's data from another, so a separate browser app holds nothing of yours to read.

What HQ does on the phone, for the length of a run:

- It closes the test browser and starts it with a debugging socket whose name is made up for that run. The flags
  file and the "app being debugged" setting that this takes are put back as they were. If the run is cut off
  before that, HQ puts them back when it ends the run, or at the next run on that phone. If another tool left a
  flags file there, HQ stops and says so.
- Before a login goes anywhere, the browser has to prove that it is the test browser: it opens an address only this
  run knows of, through the computer's door, and Android's own list of connections has to say that every connection
  to that door belongs to that app. Another app on the phone that takes the socket's name first gets no login.
- It stops if the test browser has pages open, since then somebody browses with it.
- It opens a private context, which goes when the connection does. At the end it closes the test browser, also
  when the run was cut off.
- Pages go out through the computer's own door, by `adb reverse`, so the address list holds on the phone too, and
  a site on the computer's `localhost` can be tested from the phone. That way out asks for a password made for
  the run, so other apps on the phone cannot use it, and what the browser does by itself is turned away there.
- No login and no page text is part of any `adb` command. The driver reaches the phone's browser through adb's
  own server, and no port on the computer leads to it.

The yes on the card is for one phone and one test browser on it. Another phone with the same name, or another
browser, asks again.

What is left: while a run lasts, another program on the computer could ask adb for the same connection, as it could
for everything else on a phone that trusts this computer (adb's server answers every account on it). One test at a
time runs on a phone.

## Saved logins

A website login in the Lockbox works on any computer (`docs/security/LOCKBOX.md`): HQ names it, and its
labels are `user` and `pass`. For a login with other fields, write a file on the computer that runs the
browser, which only you do:
`~/.hq/browser/profiles/<name>.json`, mode `600` (the host refuses a file other users can read):

```json
{ "name": "staging-test", "origins": ["https://staging.example.com"], "secrets": { "user": "tester@example.com", "pass": "..." } }
```

HQ names the login and a label inside it (`user`, `pass`); the value is typed into a field only when
the page is on one of the listed origins, and every reply is scrubbed of the values. Use test
accounts only. A test checks this with the real binary: no secret appears in any reply, lane file or
event log (`crates/hq-cli/tests/e2e_lane.rs`).

## Two engines, one protocol

- **ekyuma** (the default, a saved login included): the open-source Rust engine, run as `hq e2e-worker`. It reads pages the
  server renders. With `scripts: true` it also runs the page's own scripts (React apps included,
  with fetch, XHR and WebSocket through the lane's address list). It has no layout and no streams. A live page answers late: `wait` listens for a while, then `look`.
- **chromium** (the default as a phone, and for a journey or a poor connection with no login): a real
  Chromium driven through Playwright. It needs node 20 or newer on that computer. If Playwright is not there, HQ fetches its
  driver once, one package held to a known hash with no install script run, into
  `~/.hq/browser/chromium/driver`. The browser is Playwright's own if it is installed, else the Chrome
  already on the computer, started with an empty profile that is thrown away. To bring your own:

  ```sh
  mkdir -p ~/.hq/browser/chromium && cd ~/.hq/browser/chromium
  npm install playwright@1.63.0 && npx playwright install chromium
  ```

  The tab goes only to the addresses on the card, and redirects are held to the same rule. With
  `services` (on unless the call says no, and named on the card) a page may load what it is built on, such
  as scripts, fonts and its own servers, from other public addresses over https, and never from your
  computer or your network. With it off, everything is held to the list. Downloads, popups, permissions and
  service workers are off.

Where they stand, run on Linux on 2026-12-27 with Ekyuma 0.1.13, the same steps on each:

| Flow | Ekyuma | Chromium |
|---|---|---|
| Sign in: server form, two pages, form drawn by script | pass | pass |
| HQ's own app: send a chat message, open a note, open a Settings section | pass | pass |
| HQ's own app: sign in with its token | pass | pass |
| Picture of the page | pass | pass |
| Reopen an app with no network (service worker), including HQ's own | pass | pass |
| Slow link (`3g`, `2g`) | pass, on the page's clock, with no real wait | pass, really slow |
| Data used on a first load of HQ's app | counts 1,488 KB | 729 KB |
| A phone's screen, a real Android phone, parts from other public addresses (`services`) | not offered | offered |

Both speak the same lines, so one test can run on both and a difference between them is a finding. Start
one lane of each on the same target, drive both through the same steps, then `compare` with the two lane
ids: it lists the lines only one engine shows (reference codes and engine headers are ignored). That list
is the engine's to-do list.

## Limits worth knowing

- 24 lanes at once on a computer and 8 on a phone, at most 8 of them Chromium, and 3 for one helper
  or connected agent. A lane busy with a step still counts and is listed. A second call to it waits
  its turn. A lane idle for 15 minutes is stopped; one reply may take 60 s. An Ekyuma run may load pages for an hour after it starts and make 2,000 requests.
- What a lane of HQ's engine holds (4-processor Linux, release build, all lanes working at once):
  about 3 MB each on a plain page, 14 MB on a page that draws a 600-row table with scripts. 50 of
  the second kind held 680 MB together. A page that takes memory or never finishes costs its own
  lane only. Phone and Mac figures are not measured yet.
- Three at once for a helper or an outside agent.
- `e2e` is your own chat's: a helper, a team or a connector cannot start or drive its runs.
- A locked-down host opens no lane.
- What a page says is untrusted: reading one taints the chat like any web page does.
- Not yet tried on a real phone: the test in `crates/hq-host/tests/phone_lane/` stands in for `adb` and uses
  this computer's Chromium as the phone's browser.
- Not yet tried on a Mac: signing in with the Chrome already there. Not yet measured there: the engine's memory cap (Linux only), running either worker under
  `sandbox-exec`, and Chromium's own sandbox inside it.
