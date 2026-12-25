# Screen control is still pictures, desktops only

**Reason skipped:** the first slice covers looking, clicking and typing; the rest is separate work.
**Date:** 2026-12-24
**Where:** `crates/hq-screen`, `apps/hq-web/src/components/screen`
**Remove when:** live video, controls found by name, stopping when a person touches the computer, and phone screens exist, or they are dropped on purpose.

Also missing: Wayland, Windows, clipboard between devices, unlocking a locked computer. A person
at the keyboard and HQ can both move the pointer at once; only Stop everything stops HQ.
