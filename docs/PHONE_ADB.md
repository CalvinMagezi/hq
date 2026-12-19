---
audience: build
order: 32
summary: "HQ working on the plugged-in phone from the Mac over adb: a fixed typed list, a 15 minute session, a card for each install."
updated: 2026-12-18
---

# HQ reaching the phone through adb (rung 3, Mac only)

Part of the phone control expansion (rung 3: shell reach from the Mac).

## What it is

`phone_adb` is a chat tool. HQ, on a computer the owner connected, asks that computer's host to run a
small, fixed set of typed operations on the owner's plugged-in phone through `adb`. The model never
gets a shell on the phone and never supplies a word of an `adb` command.

| Piece | Where |
|-------|-------|
| The one list of what is allowed, and the checks | `crates/hq-host/src/phone_allow.rs` (portable, used by both sides) |
| The host's half: session, auto-off, lock check, `adb` runner | `crates/hq-host/src/phone_adb/` (`phone.status`, `phone.start`, `phone.stop`, `phone.run` in the gate's `ALLOWED` list) |
| The chat tool, the card text, the owner's yes | `crates/hq-tools/src/phone_adb.rs`, `phone_adb` in `owner_attestation::attested_tools()` and `hq_core::self_management::TOOLS` |
| Stop everything | `hq_tools::phone_adb::end_phone_sessions`, one step in `crates/hq-web/src/stop_everything.rs` |

## The list

Only HQ's own apps (`online.agenthq.app`, `.home`, `.keys`), and:

- `grant_permission`: `WRITE_SECURE_SETTINGS`, `POST_NOTIFICATIONS`, `READ_CALENDAR`.
- `app_op`: `GET_USAGE_STATS`, `WRITE_SETTINGS`.
- `allow_listener` and `allow_dnd`: the phone's own switches for notification access and Do Not Disturb.
- `set_role`: `home` or `assistant`.
- `put_setting`: `zen_mode`, `screen_brightness`, `screen_brightness_mode`, `screen_off_timeout`
  (at most 5 minutes), each in a safe range. A setting stays changed after the session ends. Nothing that trusts, installs or exposes (no
  accessibility, adb or unknown sources).
- `install` and `uninstall`: a file at `~/.hq/phone/apks/<package>.apk` whose SHA-256 is the one on the card.
  The host copies it, hashes the copy and installs that copy, so the file cannot change after the check.
  The signer is not verified (see below).
- `screenshot`: saved under `~/.hq/phone/shots/` (newest ten kept); only the file name comes back, never the picture or the path, and `.hq/phone` is a protected path for HQ's own file tools. Refused when
  the app in front is on the voice assistant's deny list (`ScreenContext.kt`, kept equal by a test), is
  HQ itself, or cannot be told.

Adding anything is an edit to `phone_allow.rs` with a test. It is a security decision.

## What asks the owner

- `start`: one card for a 15 minute session. It says the secure-settings permission stays on HQ's app
  until revoked.
- `install` and `uninstall`: one card each time, never covered by the session.
- Everything else on the list runs inside a live session with no card in a clean chat, and with a card
  in a chat that has read outside text. Only the owner's own chat can run them: the MCP gateway can
  only look (`status`) and `stop`.
- A helper, a team or a connector can never use the tool.

## How a session ends

After 15 minutes (not extendable), when the phone is locked or its screen is off, when the phone is
unplugged, unauthorised or stops answering, when the owner presses Stop everything, when the host is
locked down, and after 60 operations. The lock and the plug are checked before every operation, so no
operation runs on a locked phone. Stop never waits for an operation that is running.

## Setting it up on a phone

1. On the phone, turn on Developer options and USB debugging.
2. Plug it into the Mac. The phone asks "Allow USB debugging from this computer?": tick Always allow, tap Allow. Once.
3. The Mac needs `adb` (`brew install android-platform-tools`). The host also looks in the Android SDK folders.
4. Ask HQ in the chat. The host on the Mac must be a build that knows `phone.*`: HQ says so and offers `host_update` when it is not.

Wireless debugging and the grants that depend on it do not survive a reboot; USB is reliable.

## Known limits

- The install check is the file's hash, which the owner compares with the release's published one.
  Nobody checks the signer; Android checks signatures only on updates.
- The screenshot check looks at the app in focus. Split screen, picture in picture and a second display
  are not covered, and messaging, mail and Settings apps are not on the deny list.
- The lock and plug checks read `dumpsys` output that has not been tried on a real phone. An answer the
  host cannot read counts as locked.
- The session is one per computer, not per chat.

## What is not here

Revoking a grant, the "HQ is acting" chip on the phone and the audit lines in the vault belong to the
control foundation thread (T1). See `docs/techdebt/phone-adb-acting-chip-and-vault-audit.md`.
