# Screen control: what is still missing

**Reason skipped:** the slices so far cover looking, clicking, typing, phones and a live view of changed squares.
**Date:** 2026-12-24
**Where:** `crates/hq-screen`, `apps/hq-web/src/components/screen`
**Remove when:** each is built, or dropped on purpose.

Missing: Wayland, Windows, unlocking a locked Linux computer or phone. Unlocking a Mac has never run on a real one. The live view is pictures of
what changed, not a video codec: a screen that moves all over is a few pictures a second. It has not been timed
on a real Mac or phone, where `screencapture` and Android's screenshot limit are likely to set the rate.
