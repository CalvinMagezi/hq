# HQ reaching the phone through adb (rung 3, Mac only)

Plan: vault note `Notebooks/Projects/HQ/Phone-Theme/Control-Expansion-Plan.md`, thread T6.

## What it is

`phone_adb` is a chat tool. HQ, on a computer the owner connected, asks that computer's host to run a
small, fixed set of typed operations on the owner's plugged-in phone through `adb`. The model never
gets a shell on the phone and never supplies a word of an `adb` command.

| Piece | Where |
|-------|-------|
| The one list of what is allowed, and the checks | `crates/hq-host/src/phone_allow.rs` (portable, used by both sides) |
| The host's half: session, auto-off, lock check, `adb` runner | `crates/hq-host/src/phone_adb/` (`phone.status`, `phone.start`, `phone.stop`, `phone.run` in the gate's `ALLOWED` list) |
| The chat tool, the card text, the owner's yes | `crates/hq-tools/src/phone_adb.rs`, `phone_adb` in `owner_attestation::ATTESTED_TOOLS` and `hq_core::self_management::TOOLS` |
| Stop everything | `hq_tools::phone_adb::end_phone_sessions`, one step in `crates/hq-web/src/stop_everything.rs` |

## The list

Only HQ's own apps (`online.agenthq.app`, `.home`, `.keys`), and:

- `grant_permission`: `WRITE_SECURE_SETTINGS`, `POST_NOTIFICATIONS`, `READ_CALENDAR`.
- `app_op`: `GET_USAGE_STATS`, `WRITE_SETTINGS`.
- `allow_listener` and `allow_dnd`: the phone's own switches for notification access and Do Not Disturb.
- `set_role`: `home` or `assistant`.
- `put_setting`: `zen_mode`, `screen_brightness`, `screen_brightness_mode`, `screen_off_timeout`,
  `stay_on_while_plugged_in`, each in a safe range. Nothing that trusts, installs or exposes (no
  accessibility, adb or unknown sources).
- `install` and `uninstall`: a file at `~/.hq/phone/apks/<package>.apk` whose SHA-256 is the one on the card.
- `screenshot`: saved under `~/.hq/phone/shots/` (newest ten kept); only the path comes back. Refused when
  the app in front is on the voice assistant's deny list (`ScreenContext.kt`, kept equal by a test), is
  HQ itself, or cannot be told.

Adding anything is an edit to `phone_allow.rs` with a test. It is a security decision.

## What asks the owner

- `start`: one card for a 15 minute session.
- `install` and `uninstall`: one card each time, never covered by the session.
- Everything else on the list runs inside a live session with no card.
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

## What is not here

Revoking a grant, the "HQ is acting" chip on the phone and the audit lines in the vault belong to the
control foundation thread (T1). See `docs/techdebt/phone-adb-acting-chip-and-vault-audit.md`.
