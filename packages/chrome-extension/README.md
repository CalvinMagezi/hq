# Agent HQ Chrome Extension

Unpacked MV3 extension and Native Messaging bridge (`HQ-BROWSER-001` spike, `HQ-BROWSER-002` tabs and reading, `HQ-BROWSER-003` acting).

## Install

```bash
hq chrome install        # registers the native host and unpacks this extension to ~/.hq/chrome-extension/
```

Then open `chrome://extensions`, turn on Developer mode, choose **Load unpacked** and pick the folder it printed. Keep `hq host serve` running. Chrome only takes an unpacked extension from you, once in each profile, so repeat that in every profile you want HQ to reach (`hq chrome profiles` lists which still lack it). All of them stay connected at once, and `hq chrome status` lists the connected ones by name. HQ calls a profile what Chrome calls it; the toolbar popup lets you give it another name, shows the connection and has **Pause**: while paused the extension is disconnected and refuses every host command until resumed.

## Firefox (Android first)

Firefox on Android cannot start a program for an extension, so its build talks to `hq host serve` on the same device through a paired WebSocket on `127.0.0.1:47291` (`firefox/link.js`, `hq-host/src/browser_link.rs`). The host listens only after you pair, takes only extension origins, and relays nothing until both ends have proved they hold the code. The host has to run on the device the browser is on (on Android, the Termux host).

```bash
python3 packages/chrome-extension/tools/build-firefox.py   # writes target/firefox-extension/agent-hq-firefox-<version>.zip
hq chrome pair                                             # on the device with Firefox: prints the pairing code
hq chrome unpair                                           # ends it
```

Firefox installs only signed add-ons:

1. At <https://addons.mozilla.org/developers/>, submit the zip as an add-on you distribute yourself ("On your own"), and download the signed `.xpi`.
2. In Firefox for Android: Settings, About Firefox, tap the logo five times, go back to Settings, then **Install extension from file** and pick the `.xpi`.
3. Open the extension from the menu, paste the pairing code, and press **Pair**.

A new version needs signing and installing again; it does not update itself. Android may freeze or close Firefox in the background, and HQ reaches it only while it is running, so allow Firefox to run in the background in the device's battery settings.

What differs from Chrome, because Firefox gives an extension no debugger: no trusted clicks or uploads, no steps inside another site's frame, no `console_errors` (`page_errors` from a step still works), `network_errors` lists only what the page itself remembers, and screenshots come from `tabs.captureTab`.

## Command protocol

Host to extension: `{"type":"cmd","id","op","..."}` with `op` one of `tabs`, `focus`, `open`, `close`, `look`, `changes`, `act`, `act_batch`, `screenshot`, `console_errors`, `network_errors`, `describe` (role and name of controls, for the card), `login_form` (the codes of the sign-in boxes and button on a page of the sites in `allow`, for the "Sign in on Chrome" button on a Lockbox login; nothing the page wrote comes back) and `clear_filled`. Extension to host: `{"type":"cmd_result","id","profile_id","ok":true,"result":{}}` or `{"ok":false,"error":{"code","message"}}`. `look` and `changes` return `text`, lines like `[e3] button "Save"` (`[f2:e5]` inside frame 2), filtered by `scope` (`dialog`, `main`, `form`) and `query` (applied before the character cap, so a late match is not cut off). `changes` reports lines added or removed since the previous `look` or `changes` on that frame with the same `scope`, `query` and address; with no such baseline (first read, a different scope or query, or a navigation) it returns a fresh read marked `first`. Run the extension tests with `node --test packages/chrome-extension/test`. Password values and cookies are never read.

## Acting (Slice 2)

`act` (`step`) and `act_batch` (`steps`, at most 8, stops at the first failure) run steps `click`, `hover`, `focus`, `fill`, `select`, `check`, `uncheck`, `press`, `scroll`, `back`, `forward`, `reload`, `upload` and `fill_secret`, addressed by the `[eN]` codes from `look`. Tier A (default) is plain page events from the content script, with no debugger infobar. Tier B attaches `chrome.debugger` for that one step, and always detaches, when Tier A reports `not_actionable` or cannot reach the frame, or the step says `trusted: true`, targets a cross-origin iframe, or is an `upload`. The result is `{ok, steps, diff: {url, added, removed, dialogs, popups}}`. `screenshot` returns a downscaled JPEG; a reply over 400 KB goes out as `cmd_chunk` messages that the host puts back as `data_b64`. `console_errors` and `network_errors` listen on the tab for `wait_ms` through the debugger (network URLs lose their query strings; no headers are returned).

Tiers (`crates/hq-host/src/browser_policy.rs`): 0 reads and steps that only scroll, free; 1 `act` needs the host's session grant, 30 minutes unless the `grant` call asks for more (`minutes`, at most 480; the owner's card says how long); 2 `grant`, `upload`, `fill_secret` and any step marked `sensitive` ask the owner on a card, and the page step refuses a control named like a payment or deletion unless marked; 3 reading password values or cookies is blocked in the tool, the host and this extension.

A click on a covered plain `http(s)` link is followed by the link itself. Any other covered control reports `target_covered` with what lies over it. `wait` holds until the address contains `url_contains`, `text` shows, `gone_text` is gone or a new tab opens (`new_tab`), for at most 15 seconds, and says whether it was met. HQ's own app marks its page (`meta[name="agent-hq-app"]`), and the extension reads and scrolls it but never presses or types in it, so a grant cannot be used to answer HQ's own cards.

**Saved logins** (`docs/plans/browser-credentials.md`). The model names a login and a field; the host reads the value after the card and sends it here for one step. `content.js` types it only into a password field (or a text, email or telephone field for the username), in a frame and a form whose addresses are on that login's list, and never reads it back: `look` and screenshots withhold that field for as long as the document lives. A `fill` or a typed key into a password, one-time-code, PIN or card field is refused whatever the card said.

`cargo test -p hq-cli --test browser_live -- --ignored` (Linux, node with Playwright) runs signing in, a trusted click and an upload against a real Chromium. The cross-origin iframe offset is still covered by fake-Chrome tests only.

What the host and the tool enforce around those tiers (`browser_approval.rs`, `browser.rs`):

- The host hands out a one-use challenge, good for two minutes. An owner's card becomes a signed answer to it, naming the method, a digest of the exact call and the session, and the host spends it once. Challenges live only in that host's memory, so a restart or another computer cannot be made to take one again. The session that comes with a call is signed the same way, for that call only.
- A revoke names its session and proves it; one that cannot ends nothing. `browser.revoke_all` (the owner's stop, never one of the tool's actions) ends every grant, and Stop everything calls it on every computer it can reach. A grant that was being made when a revoke came in does not start, and a batch looks at its grant again right before each step is sent.
- Every act is pinned to the tab and origin the card named, checked in the host before each step and again in the extension.
- A trusted (debugger) click is refused when something covers the control at the point it would land, and a click inside an iframe is refused when two frames share that address or the page covers the frame there. The control is looked at again after the pointer arrives. An upload goes to the input element itself, which the debugger takes from the page reader's own world.
- From another computer (a phone as the hub, Chrome on a Mac) the hub signs approvals and session proofs with the gate key it calls that host with, and the host checks them against `gate_authorized_keys`, so a key the owner takes off that list stops working at once. A host with no such key (ssh, or not set up) is refused before the owner is asked (`docs/techdebt/browser-acting-open-items.md`).

## With nobody at the computer

`watch.js` handles the three things that used to need a person at the screen, for steps HQ runs.

- **Message boxes.** While a step runs, and for a few seconds after, the page's `alert`, `confirm` and `prompt` are answered inside the page and listed in `pop_ups`. The answer is always Cancel: saying OK to a site's own question is left to you. A box that appears later than that still holds the tab; a `reload` step clears it.
- **Errors.** `page_errors` lists what the page logged, threw or failed to fetch during the step.
- **Downloads.** A file the step's site sends is listed in `downloads` with its path on that computer, and `wait` with `download: true` holds until it has arrived. `host_file` `get` brings it to the vault. A helper on a lent site is not told about downloads.

`watch.js` runs in the page's own world, so a page can see and undo it; what it reports is untrusted like any page text.

## What an agent can count on

- **Profiles by name.** The extension cannot ask Chrome which profile it is in, so the host looks for the random id the extension made for itself in each profile's storage for this extension (`Local Extension Settings/<extension id>/`), and nothing else there. `profile` takes that name or the id. With several profiles connected and none named, `tabs` lists all of them, and a `tab_id` picks its own profile. `HQ_CHROME_DATA_DIR` points at a Chrome kept somewhere else.
- **Keys.** `press` takes `Enter`, `Escape`, or one held with others (`Meta+K`, `Control+Shift+P`, `Shift+Tab`). Shortcuts are page events, never debugger input, so the browser does not act on them. Copy, cut and paste are refused. `Control+Enter` and `Meta+Enter` send, so they need the owner's card. Plain Enter submits a form only from a one-line field whose page did not handle the key itself.

- **A code belongs to one page load.** Numbers start somewhere new in every document, so a code from before a navigation is `not_found` and never names another element. A step after which the page loaded anew says so, and waits for the load first.
- **No silent "ok".** A disabled or read-only control, a `check` on something with no checked state, a `select` on a drawn drop-down and a `fill` on a button each say what is wrong. A scroll that moved nothing says so. A `select` that matched nothing lists the choices.
- **Seeing.** `look` marks dialogs at both ends, and controls as expanded, collapsed, pressed, selected, current, required, invalid or read-only. A control with no words shows its `data-testid`, `name` or `id`. `links: true` adds addresses. A cut read returns `next_from`; pass it as `from` for the rest. `screenshot` reaches the model as a picture (`crates/hq-tools/src/browser/shot.rs`).
- **Sharing.** Commands that need one tab's debugger, and steps on one tab, wait their turn for up to eight seconds. `changes` compares with the caller's own last read. `tabs` names the helper whose tab it is.

## Lending to a helper

The `browser` action `lend` (a card: `helper`, `origins`, `minutes` up to 480) lets one helper HQ started use those sites through its own tool, `helper_browser`. The host holds the lend (`crates/hq-host/src/browser/lend.rs`): the helper reaches only tabs it opened (and popups from them), only on the lent sites, and cannot upload, type a saved login or take a step marked sensitive. Every command to the extension carries `allowed_origins`, and the extension checks the page and each frame against it when it runs. The helper's tabs sit in a tab group named `HQ <helper>`. `revoke` from the chat that lent, and Stop everything, end it.

## Meeting notes from Meet captions

On a Google Meet call the popup shows "Take notes". `meet.js` turns captions on, reads them and shows
a badge with a Stop button; `meet-bg.js` keeps each line until the host answers `meet_ack`.
A reloaded page goes on with the same recording, and the extension does not update itself while one
runs.

- Extension to host: `{type:"meet_lines", session, batch, meeting:{code,title,started_at}, lines:[{id,who,text,at}], ended}`.
  A line keeps its `id` while Meet rewrites it.
- Host to extension: `{type:"meet_ack", session, batch}`, sent once the lines are on disk in `~/.hq/meet/`.
- The hub reads finished meetings with `browser.meet_list`, `browser.meet_read` and `browser.meet_done`
  (`crates/hq-tools/src/intake/captions.rs`).

No audio is recorded and nobody else in the call is told. `meet.js` reads the page by label and shape,
not by Meet's class names; if Meet changes, the badge says captions are off or that it heard nothing.

## Slice 0 notes

Minimal prototype notes below.

- **Native Messaging Host**: `online.agenthq.browser`
- **Deterministic Extension ID**: `jddbookhelkaogbnogonmockhfhafpbn`
- **Allowed Origin**: `chrome-extension://jddbookhelkaogbnogonmockhfhafpbn/`
- **Default Unix Socket**: `~/.hq/chrome-bridge.sock` (`0600`)

The `"key"` in `manifest.json` is an RSA-2048 SubjectPublicKeyInfo public key generated solely to pin the unpacked extension ID across reloads and profiles. Its private key was discarded at generation time.

## Files

| File | Purpose |
| --- | --- |
| `manifest.json` | MV3 manifest with pinned public `"key"` and minimal permissions (`nativeMessaging`, `debugger`, `tabs`, `alarms`, `storage`, `scripting`, `tabGroups`, `webNavigation`, `downloads`) |
| `background.js` | Service worker: `hello`, keep-alive, reconnect backoff, the `cmd` handlers and the pause switch (`cdp_probe` is kept from Slice 0) |
| `content.js` | Runs in every frame; builds the `look` and `changes` outline |
| `watch.js` | Message boxes, page errors and downloads while HQ acts |
| `cue.js` | Shows a small "Agent HQ is reading this page" cue (top frame only, closed shadow root, ignores the pointer, gone after about two seconds) while HQ reads the page |
| `popup.html`, `popup.js` | Connection status, profile, last command (name, time and outcome only, never what it read) and the Pause / Resume switch |
| `icons/` | Toolbar icons, `connected-`, `paused-` and `disconnected-` at 16, 32, 48 and 128 px, painted by `background.js` from the connection and pause state. Generated from the HQ app icon by `tools/make-icons.py`; embedded in `hq-host::chrome_install` |
| `online.agenthq.browser.json` | macOS Native Messaging host manifest template pinned to `chrome-extension://jddbookhelkaogbnogonmockhfhafpbn/` |
| `hq-chrome-bridge.sh` | Wrapper for an installed `hq` (`$HQ_BIN`, default `~/bin/hq`); the runbook below generates its own for a fresh build |

## macOS Live Verification Runbook

Run these steps on the host macOS machine (outside the sandbox):

### 1. Build `hq`

```bash
cargo build --release -p hq-cli
REPO_ROOT="$(pwd)"
HQ_BUILT="$REPO_ROOT/target/release/hq"
"$HQ_BUILT" chrome-bridge --help
```

### 2. Install the Native Messaging Host Manifest

Chrome does not see your shell's environment, and an installed `~/bin/hq` may predate `chrome-bridge`. Write a local wrapper that names the binary you just built, and point the manifest at it. Both paths must be absolute (no `~`). Run this in the same terminal as step 1:

```bash
HOST_DIR="$HOME/Library/Application Support/Google/Chrome/NativeMessagingHosts"
WRAPPER="$HOST_DIR/hq-chrome-bridge-dev.sh"
mkdir -p "$HOST_DIR"
printf '#!/bin/sh\nexec "%s" chrome-bridge "$@"\n' "$HQ_BUILT" > "$WRAPPER"
chmod 755 "$WRAPPER"

sed "s|/ABSOLUTE/PATH/TO/packages/chrome-extension/hq-chrome-bridge.sh|$WRAPPER|" \
  "$REPO_ROOT/packages/chrome-extension/online.agenthq.browser.json" \
  > "$HOST_DIR/online.agenthq.browser.json"
```

### 3. Start the Probe Server

In the same terminal:

```bash
"$HQ_BUILT" chrome-bridge serve
```

Verify socket permissions in a second terminal:

```bash
stat -f '%Lp %N' "$HOME/.hq/chrome-bridge.sock"
# Expected: 600 /Users/<you>/.hq/chrome-bridge.sock
```

### 4. Load the Unpacked Extension in Two Chrome Profiles

1. Open **Chrome Profile 1** -> navigate to `chrome://extensions` -> enable **Developer mode** -> click **Load unpacked** -> select `packages/chrome-extension/`.
2. Confirm the loaded extension ID is `jddbookhelkaogbnogonmockhfhafpbn`.
3. Open **Chrome Profile 2** -> repeat **Load unpacked** on the same `packages/chrome-extension/` directory.
4. Confirm Profile 2 also shows ID `jddbookhelkaogbnogonmockhfhafpbn`.

In the `hq chrome-bridge serve` terminal, type:

```text
profiles
```

Confirm two distinct `profile_id` entries appear with their respective open `tabs`.

### 5. Verify >2-Minute Idle Keep-Alive

Leave both Chrome windows idle for more than 2 minutes (Chrome normally suspends MV3 service workers after ~30 seconds of inactivity. `chrome.alarms` has a 30-second minimum period in packed builds, so `background.js` sends a keep-alive `ping` every 30s, and the `pong` the server sends back is port traffic that resets the idle timer. The alarm alone is not what keeps the worker alive.)

After >2 minutes, run in the probe server terminal:

```text
profiles
ping <profile_id_1>
ping <profile_id_2>
```

Both profiles should still be registered with recent `last_seen_ms` timestamps and return `pong` immediately.

### 6. Run `cdp_probe` on a Normal Tab and a `chrome://` Tab

1. Open `https://example.com` in Profile 1 and `chrome://extensions` in Profile 1 (or Profile 2).
2. Run `profiles` to get the integer `tab_id` for each tab (reload the extension or open a fresh connection if needed to refresh the initial tab list).
3. Probe the normal tab:

```text
probe <profile_id_1> <https_tab_id>
```

Expected: `ok: true` with `result.eval.url` (`"https://example.com/"`), `result.eval.title`, and `result.input_dispatch_mouse_event_ready: true`, followed by clean debugger detach (the "started debugging this browser" banner disappears).

4. Probe the `chrome://` tab:

```text
probe <profile_id_1> <chrome_tab_id>
```

Expected: `ok: false` with `error.code: "restricted_tab"` and a clear message; the service worker stays connected and does not crash.

### 7. Cleanup

Type `quit` in the probe server terminal to stop the server and remove `~/.hq/chrome-bridge.sock`. Then delete `online.agenthq.browser.json` and `hq-chrome-bridge-dev.sh` from the `NativeMessagingHosts` directory.
