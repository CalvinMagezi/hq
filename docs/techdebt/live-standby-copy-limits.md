# The live standby copy is kept but not yet used, and is not shown in the app

**Reason skipped:** the first slice is the copy itself; taking over from it changes the take-over
path and the phone app, which needs its own change.
**Date:** 2026-12-26
**Where:** `crates/hq-backup/src/mirror/`, `crates/hq-cli/src/commands/bridge_standby.rs`

- "Make this phone the HQ" still restores the pulled backup, not the live copy.
- A phone's copy age shows only on the hub (`hq bridge standby`), not in the app.
- Only the hub's mobile data is guarded. A standby on a phone hotspot downloads all the same.
- On a disk that does not tell `Note.md` from `note.md` (macOS by default), two such notes share
  one file in the copy.
- A file over 8 MB that is rewritten every few seconds keeps the copy from ever being whole.
- A second database in the vault is copied as plain files, as a backup copies it.
- The hub keeps the last four states it sent. With more than two standbys taking turns, one is
  asked for its whole list of chunks again (about 2 MB for a 200 MB database).
