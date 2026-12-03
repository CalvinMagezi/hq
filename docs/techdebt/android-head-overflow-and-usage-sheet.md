# The Android head has no overflow menu under 340 dp and no usage sheet

**Reason skipped:** the brief for the new look asked for the Needs-you pill to shorten to its count under 360 dp and for a tap on the usage line to open usage; the boards also draw a usage sheet and a three-item overflow menu, which no brief line covers.
**Date:** 2026-12-03
**Where:** `apps/android/app/src/main/kotlin/example/hq/spike/ui/shell/HqShell.kt`, `apps/android/app/src/main/kotlin/example/hq/spike/ui/shell/ChatHead.kt`
**Remove when:** the usage sheet (board N-Phone-Usage) and the overflow menu (board N-R-340-Chat) are built.

A tap on the usage line opens the existing Spending or AI service page in Settings, the same place the old balance chip led to, not the bottom sheet the board draws with the balance, the limit and a read-from-the-provider caption. On the 340 dp board, Search, Spending and Settings fold into one menu; the phone keeps all three buttons and relies on the status line stacking under the title and ellipsizing.

The board's "Offline · sends later" wording is also not used: while HQ is not connected the head keeps the existing connection words ("Offline", "Reconnecting", "HQ has stopped"), which open the connection sheet.
