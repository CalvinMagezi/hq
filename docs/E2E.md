---
audience: build
order: 33
summary: "Browser tests from chat: HQ drives one of your own web apps in a lane, with the Ekyuma engine or Chromium, and never holds a password."
updated: 2026-12-08
---

# Browser tests (`e2e`)

HQ can test one of your own web apps in a browser, from chat, without ever holding a password.
Design and reasons: `docs/plans/e2e-browser-testing-and-desktop.md` (the study) and
`docs/plans/agent-engine-pure-rust.md` (the engine).

## How a run goes

1. You ask HQ in the main chat, for example "test sending a chat message on localhost:3000".
2. HQ calls `e2e` with `action: start`. **One card** asks you: the app's origin, any other origins
   the browser may reach, the saved logins it may use, and the computer it runs on. After you
   approve, HQ opens pages, reads them and presses buttons without asking again for each step.
3. HQ reads a page with `look` (roles, names and reference codes, not pixels), acts by those codes,
   and ends with `finish` (`passed`, `failed` or `stopped`).
4. The desktop app's Browser tests panel shows each lane while it runs (`~/.hq/desktop/lanes/<id>.json`)
   and for 24 hours after it ends. The run's event log (visited addresses with queries removed, no
   page text) is saved under `~/.hq/browser/runs/<id>/`.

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

- **ekyuma** (default): the open-source Rust engine, run as `hq e2e-worker`. It reads pages the
  server renders. With `scripts: true` it also runs the page's own scripts (React apps included,
  with fetch, XHR and WebSocket through the lane's address list). It has no layout and no streams. A live page answers late: `wait` listens for a while, then `look`.
- **chromium**: a real Chromium driven through Playwright, for pages that need scripts. It needs
  node and Playwright on that computer:

  ```sh
  mkdir -p ~/.hq/browser/chromium && cd ~/.hq/browser/chromium
  npm install playwright@1.63.0 && npx playwright install chromium
  ```

  The host writes `worker.cjs` there itself. The worker blocks every address the lane's list does
  not name (pages, scripts, images, fetches, websockets), turns off downloads, popups, permissions
  and service workers, and speaks the same lines as the engine, so one test can run on both and a
  difference between them is a finding. Start one lane of each on the same target, drive both
  through the same steps, then `compare` with the two lane ids: it lists the lines only one engine
  shows (reference codes and engine headers are ignored). That list is the engine's to-do list.

## Limits worth knowing

- Eight lanes at once per computer; a lane idle for 15 minutes is stopped; one reply may take 60 s.
- Starting a run needs your own chat: a helper, a team or a connector cannot start or drive one.
- A locked-down host opens no lane.
- What a page says is untrusted: reading one taints the chat like any web page does.
- Not yet measured on a Mac: the engine's memory cap (Linux only), running either worker under
  `sandbox-exec`, and Chromium's own sandbox inside it.
