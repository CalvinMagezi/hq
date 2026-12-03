# The Android usage sheet leaves out figures HQ has no source for, and the head keeps its plain offline words

**Reason skipped:** the usage sheet and the More menu are built from the board, but every figure on the sheet is read from what `/api/settings`, `/api/usage/providers`, `/api/copilot-usage` and `/api/budgets` already answer. Where those routes hold nothing, the row is not drawn, and the board's "Offline · sends later" wording has no send to hold.
**Date:** 2026-12-03
**Where:** `apps/android/app/src/main/kotlin/example/hq/spike/ui/usage/UsageDetail.kt`, `apps/android/app/src/main/kotlin/example/hq/spike/ui/usage/UsageSheet.kt`, `apps/android/app/src/main/kotlin/example/hq/spike/ui/shell/HqShell.kt`
**Remove when:** the server reports a Copilot spend and a weekly and monthly limit in a form the sheet can read, and a send can be held while HQ is offline (see `held-send-undo-and-allowed-offline.md`).

What the sheet does not show, and why:

- **Spent, on the GitHub Copilot plan.** The plan is counted in requests, not money. `/api/copilot-usage` gives requests left and a burn rate over windows of hours, with no figure for today, this week or this month, so the Spent block is left out and the sheet says "requests left" in place of "left".
- **Spent, where the provider answers only some of the three.** A figure the provider leaves out is left out. HQ's own record is not mixed into a provider's figures, because the two do not measure the same thing. When the provider gives none, HQ's own record is shown and the sheet says so.
- **Weekly and monthly limits.** The board draws the daily limit only. A weekly or monthly limit shows on the Spending page, one tap from the sheet.
- **The reset time in HQ's own zone.** The sentence names midnight UTC in the phone's time zone, as the Spending page does, not in the zone chosen under Settings, Time zone.
- **Refresh while open.** The sheet shows what the last minute's read said; it does not read again while it is open.

The board's "Offline · sends later" is not used. While HQ cannot be reached the head keeps the existing connection words ("Offline", "Reconnecting", "HQ has stopped"), which open the connection sheet, because the phone holds no send to say "later" about.
