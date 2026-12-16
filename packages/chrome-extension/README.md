# Agent HQ Chrome Extension — Slice 0 (Spike)

Minimal unpacked MV3 extension and Native Messaging bridge prototype for `HQ-BROWSER-001`.

- **Native Messaging Host**: `online.agenthq.browser`
- **Deterministic Extension ID**: `jddbookhelkaogbnogonmockhfhafpbn`
- **Allowed Origin**: `chrome-extension://jddbookhelkaogbnogonmockhfhafpbn/`
- **Default Unix Socket**: `~/.hq/chrome-bridge.sock` (`0600`)

The `"key"` in `manifest.json` is an RSA-2048 SubjectPublicKeyInfo public key generated solely to pin the unpacked extension ID across reloads and profiles. Its private key was discarded at generation time.

## Files

| File | Purpose |
| --- | --- |
| `manifest.json` | MV3 manifest with pinned public `"key"` and minimal permissions (`nativeMessaging`, `debugger`, `tabs`, `alarms`, `storage`) |
| `background.js` | Service worker handling `hello`, `ping`/`pong` keep-alive, `cdp_probe`, and exponential reconnect backoff |
| `online.agenthq.browser.json` | macOS Native Messaging host manifest template pinned to `chrome-extension://jddbookhelkaogbnogonmockhfhafpbn/` |
| `hq-chrome-bridge.sh` | Executable wrapper invoked by Chrome (`exec "$HQ_BIN" chrome-bridge "$@"`) |

## macOS Live Verification Runbook

Run these steps on the host macOS machine (outside the sandbox):

### 1. Build `hq`

```bash
cargo build --release -p hq-cli
export HQ_BIN="$(pwd)/target/release/hq"
```

### 2. Install the Native Messaging Host Manifest

Chrome requires an absolute path (no `~`) in `"path"`:

```bash
REPO_ROOT="$(pwd)"
HOST_DIR="$HOME/Library/Application Support/Google/Chrome/NativeMessagingHosts"
mkdir -p "$HOST_DIR"
chmod +x "$REPO_ROOT/packages/chrome-extension/hq-chrome-bridge.sh"

sed "s|/ABSOLUTE/PATH/TO|$REPO_ROOT|g" \
  "$REPO_ROOT/packages/chrome-extension/online.agenthq.browser.json" \
  > "$HOST_DIR/online.agenthq.browser.json"
```

If `hq` is not at `~/bin/hq`, symlink or copy it there (or edit `HQ_BIN` in `hq-chrome-bridge.sh`):

```bash
mkdir -p "$HOME/bin"
ln -sf "$REPO_ROOT/target/release/hq" "$HOME/bin/hq"
```

### 3. Start the Probe Server

In a terminal:

```bash
"$HOME/bin/hq" chrome-bridge serve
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

Type `quit` in the probe server terminal to stop the server and remove `~/.hq/chrome-bridge.sock`.
