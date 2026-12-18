# phone_adb has no "HQ is acting" chip on the phone and writes its audit to the Mac, not the vault

**Reason skipped:** the control foundation (T1: `ControlState`, the chip, the vault audit writer) was being built in a sibling thread while this one was written; this change adds the seam, not a second copy of it.
**Date:** 2026-12-18
**Where:** `crates/hq-host/src/phone_adb/mod.rs`, `crates/hq-tools/src/phone_adb.rs`
**Remove when:** T1 has landed and the Mac host's session state (`phone.status`: `session.open`, `seconds_left`) is published into the `control` object of the HQ state JSON, and the audit lines in `~/.hq/phone/audit.log` (epoch, kind, outcome code, no text) are written to the owner's vault by T1's audit writer.

Until then a live session shows nowhere on the phone, and the plan's guardrail 2 is only partly met: the
session is bounded (15 minutes, ends on lock) and the owner can end it with Stop everything, but the
phone does not say that HQ is acting. The audit file is owner-only on the Mac and carries ids and
outcome codes only.

A session that ends because the phone locked is noticed at the next operation or `status` call, not the
instant it locks. No operation runs on a locked phone either way, because the check comes first.
