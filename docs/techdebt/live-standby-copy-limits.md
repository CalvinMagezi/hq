# The live standby copy has limits

**Reason skipped:** the first slices are the copy and taking over from it by hand on a phone.
**Date:** 2026-12-26
**Where:** `crates/hq-backup/src/mirror/`, `crates/hq-cli/src/commands/bridge_standby.rs`,
`apps/android/.../bridge/Takeover.kt`

- A computer can write its copy out (`hq bridge standby --export`) but has no step that starts HQ
  from it.
- A planned move ("Move HQ to this phone") still uses the backup and the seven words.
- Only the hub's mobile data is guarded. A standby on a phone hotspot downloads all the same.
- On a disk that does not tell `Note.md` from `note.md` (macOS by default), two such notes share
  one file in the copy.
- A file over 8 MB that is rewritten every few seconds keeps the copy from ever being whole.
- A second database in the vault is copied as plain files, as a backup copies it.
- The hub keeps the last four states it sent. With more than two standbys taking turns, one is
  asked for its whole list of chunks again (about 2 MB for a 200 MB database).
- A move leaves the Lockbox, the app's stored keys and most settings behind (backup set-up among
  them), and computers paired with the old hub have to be paired again.
- Up to about a minute of writes is missing from the copy when the hub drops. The old phone keeps
  them in the backup it takes when it steps aside, but nothing brings them across.
- A hub taken over with the backup words gets the carried privacy rules only when a live copy of
  that hub is also kept beside its config.
