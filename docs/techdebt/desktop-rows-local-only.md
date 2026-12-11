# A desktop terminal pane on a paired remote computer gets no registry row or identity

**Reason skipped:** the daemon delivers a pane's credentials by writing a file in the terminals host's run directory, which it can only do on its own computer. Handing them to a remote desktop would need a write call through `desktop.term`, which today only looks and types.
**Date:** 2026-12-11
**Where:** `crates/hq-tools/src/harness_session/desktop_adopt.rs`, `crates/hq-host/src/desk_term.rs`
**Remove when:** `desktop.term` has an owner-only call that stores a pane's session secret, and `desktop_adopt::sweep` walks every paired desk host.

Rows and identities cover the desktop app on the same computer as the HQ daemon. The note is `docs/plans/space-awareness-w4.md`.
