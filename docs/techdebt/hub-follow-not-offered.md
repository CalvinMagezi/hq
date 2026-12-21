# Following a phone: what is still open after the front door

**Reason skipped:** the app now opens the shown HQ by itself while a follow target is set (`FollowFront`,
`ShellActivity`), and first run has "Add this phone to my HQ" (`ui/firstrun/Join.kt`). Android code is
compiled in CI only and has not run on two phones, so what remains waits for a first real run.
**Date:** 2026-12-21
**Where:** `apps/android` (`ShellActivity`, `ui/firstrun`, `ui/pairing`)
**Remove when:** the two-phone run (add a phone from first run, cold start on the follower, hub off and back)
has been done, and the items below are built or dropped.

Open:
- The follower's own HQ is not put in standby by the front door. Without a model key it stays idle, but
  `files/mode` is left as first run found it, per slice 4 of `docs/plans/hub-follow-and-failover.md`.
- "Use this phone's own HQ for now" closes the front door for this start only and keeps the follow target.
  Clearing it is still "Show this phone's own HQ" under Pair a device.
- Nothing turns the web token over when a follower is removed, and the phone does not yet show which
  followers are allowed after a restart (the list is known only from the last change).
- A pairing link opened from outside the app during first run is offered only as a gift code, not as an
  add-a-phone code.
