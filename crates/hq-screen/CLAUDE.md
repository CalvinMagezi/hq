# hq-screen

See and control the screen of the computer this process runs on. `pub fn call(method, params)` is the
only way in: `screen.status`, `screen.look`, `screen.act`. It is served by the host (`hq-host`,
`server/desk_arm.rs`), allowed through the gate, fenced for `screen.act` (`hq-lease`) and reached
from two places: `hq-web/src/screen_api.rs` (the owner) and `hq-tools/src/computer_screen.rs` (HQ,
chat only, one owner card per computer). Keep it out of the MCP registry.

- `x11.rs` and `mac.rs` implement `trait Screen`. Another platform adds a file, not a branch.
- Test against a real X server: `xvfb-run -a cargo test -p hq-screen -- --ignored`.
- Coordinates on the wire are fractions of the display (0 to 1), never pixels.
- A failed action releases whatever it was holding down. Keep that when adding actions.
- With Skip permissions on, `skip_permissions.rs` judges a call from its `effect` marks and typed text.
- While HQ drives, `hq-web/src/screen_hands.rs` refuses what only the owner may do. Every changing
  route is in its `is_a_yes` or in `screen_hands/safe_routes.txt`; a test fails for one in neither.
- Owner notes: `docs/SCREEN_CONTROL.md`.
