# phone_adb has no "HQ is acting" chip on the phone and writes its audit to the Mac, not the vault

**Reason skipped:** the control foundation (T1: `ControlState`, the chip, the vault audit writer) was built in parallel with this; this change added the seam, not a second copy of it. T1 has since landed, and the two are still not joined.
**Date:** 2026-12-18
**Where:** `crates/hq-host/src/phone_adb/mod.rs`, `crates/hq-tools/src/phone_adb.rs`
**Remove when:** the Mac host's session state (`phone.status`: `session.open`, `seconds_left`) is published into the `control` object of the HQ state JSON, and the audit lines in `~/.hq/phone/audit.log` (epoch, kind, outcome code, no text) are written to the owner's vault by T1's audit writer.

Until then a live session shows nowhere on the phone, and the plan's guardrail 2 is only partly met: the
session is bounded (15 minutes, ends on lock) and the owner can end it with Stop everything, but the
phone does not say that HQ is acting. The audit file is owner-only on the Mac and carries ids and
outcome codes only.

A session that ends because the phone locked is noticed at the next operation or `status` call, not the
instant it locks. No operation runs on a locked phone either way, because the check comes first.

Two more shortcuts in the same change, kept here so they are not lost:

- **Signer not verified.** `install` checks the file's SHA-256 against the card, and the owner compares that with the release's published one. No `apksigner` check runs on the Mac, so a file the model could write under `~/.hq/phone/apks` (the folder is a protected path for HQ's own file tools) is trusted by hash only. Remove when the host can run `apksigner verify` against HQ's release certificate fingerprint.
- **Screenshot guard is the focused app only.** Split screen, picture in picture and other displays are not looked at, and there is no allow list: messaging, mail and Settings apps are not on the deny list. Remove when the deny list is shared with a list of apps a screenshot may be taken of.
