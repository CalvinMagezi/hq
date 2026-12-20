# Showing another phone's HQ is not the app's front door yet

**Reason skipped:** the pairing screen now has "Show its HQ here" and "Let it show this HQ" on each
paired phone, and the follow page shows the other phone's web app. It is reached only from Pairing,
so the Note 10+ opens its own HQ first and the owner goes to the pairing screen to switch. Android
code is compiled in CI only and has not run on a phone, so the front door waits for a first real
run.
**Date:** 2026-12-20
**Where:** `apps/android` (`ShellActivity`, `ui/pairing`)
**Remove when:** the app opens the shown HQ by itself while a follow target is set, and keeps its
own HQ in standby (`files/mode`), per slice 4 of `docs/plans/hub-follow-and-failover.md`.

Also open: nothing turns the web token over when a follower is removed, and the phone does not
yet show which followers are allowed after a restart (the list is known only from the last change).
