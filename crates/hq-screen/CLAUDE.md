# hq-screen

See and control the screen of the computer this process runs on. `pub fn call(method, params)` is the
only way in: `screen.status`, `screen.look`, `screen.ui` (what is on screen by name), `screen.act`. It is served by the host (`hq-host`,
`server/desk_arm.rs`), allowed through the gate, fenced for `screen.act` (`hq-lease`) and reached
from `hq-web/src/screen_api.rs` (the owner), `hq-tools/src/computer_screen.rs` (HQ's chat, one owner
card per computer) and `computer_screen/outside.rs` (outside agents over `/mcp`: a card names the
agent, looking asks too, and a caller the server cannot name is refused). Never serve screens to a
caller without that card, or from a process where `driving()` cannot hold the owner's buttons.

- `x11.rs`, `mac.rs`, `phone.rs` (an Android phone over `adb`) and `app.rs` (the phone HQ runs on,
  through the HQ app) implement `trait Screen`. Another platform adds a file, not a branch.
- Windows is `win.rs` and `win_ui.rs`, run by the `hq-screen` program (`bin/hq-screen.rs`) in the signed-in person's
  session, because HQ's host there runs in WSL2 and has no screen. `link.rs` joins them: the host listens on WSL's
  loopback, the program dials in, both prove they hold the key in `~/.hq/windows-screen.json`, and only `screen.*`
  crosses. A new platform rule goes in `win.rs`, never in the link. CI runs `tests/windows_desktop.rs` on a real
  desktop.
- The phone HQ runs on is listed as `this-phone` and is not a host: `hq-tools/src/phone_app.rs` holds
  the socket the app's `screen/HqScreenService.kt` connects to. The app decides what HQ is kept out
  of; every request says whether it is the owner's own.
- Names: a platform returns `Element`s (`mac_ax.rs`, `phone_ui.rs`, the app's `screen/ScreenTree.kt`); `elements.rs`
  flattens, matches and lists them once for all. A name matches whole, never in part: it is what gets judged before a press.
- A call not marked `owner` stops when the pointer is not where HQ left it (`takeover.rs`). Only the web routes mark it.
- `ocr.rs`, `tesseract.rs`: where a screen cannot list names (X11), `run.rs` reads them off its picture with `tesseract` on that computer,
  after the password windows are blacked out. Those are words, not controls: pressed by clicking, never filled.
- `only.rs`: control limited to one app (`screen.app_look`, `screen.app_ui`, `screen.app_act`, with `app`). The picture
  is that app's front window with its menus and dialogs, everything else black; places are fractions of it. On a Mac each
  window is pictured by itself (`Screen::capture_window`), elsewhere the rest is blacked out. Whatever a new platform or
  method adds must not let another app's pixels or names into these answers. Methods of their own, so an old host refuses.
  Test: `xvfb-run -a -s -noreset cargo test -p hq-screen one_app_on -- --ignored` (xterm and tesseract).
- `private.rs`: password and authenticator apps' windows are blacked out of pictures and closed to input for any call not
  marked `owner`. A desktop platform lists its windows front to back in `Screen::windows`.
- Phones have their own methods (`screen.phone_look`, `screen.phone_ui`, `screen.phone_act`), so a host too old to know
  them refuses instead of acting on its own screen. `hq-host/src/screen_phone.rs` finds `adb` and
  keeps HQ out of some apps unless the call is marked `owner`, which only the web routes do.
- Test against a real X server: `xvfb-run -a -s -noreset cargo test -p hq-screen -- --ignored`.
- `screen.clipboard` and `screen.unlock` are the owner's alone: they need `owner`, the web routes are refused while
  HQ drives, and HQ's chat tool never calls them. `screen.unlock_set` and `screen.unlock_forget` are not in the gate, so
  a password is stored only on the machine itself. `unlock.rs` types it only while the system says the screen is locked
  and stops after two failures; `mac_lock.rs` keeps it in the Keychain. Never return, log or echo it.
- A trip to a phone costs more than what it asks for, over Wi-Fi most of all: send a new command through `Phone::run`,
  which carries the wake with it, and keep what rarely changes in `phone_memory.rs` (screen size, and which of PNG or
  packed dots is quicker on that phone). The owner's own look takes no turn, so their tap never waits for a picture.
- The live view (`live.rs`): a `screen.look` with `patches` answers with the squares that changed since `since`,
  and `wait_ms` holds it until something does. The last pictures sent are kept in memory for a minute to compare
  with. The wait must stay well under `SCREEN_CALL_TIMEOUT`, and it never holds `TURN`.
- Coordinates on the wire are fractions of the display (0 to 1), never pixels.
- A failed action releases whatever it was holding down. Keep that when adding actions.
- With Skip permissions on, `skip_permissions.rs` judges a call from its `effect` marks and typed text.
- While HQ drives, `hq-web/src/screen_hands.rs` refuses what only the owner may do. Every changing
  route is in its `is_a_yes` or in `screen_hands/safe_routes.txt`; a test fails for one in neither.
- Owner notes: `docs/SCREEN_CONTROL.md`.
