# Team screens: read and stop only, no sign-off card, no per-team allowance total

**Reason skipped:** slice one of workstream T9 shows the teams that exist and stops one. The sign-off card needs a plan HQ can ask about, and templates do not start anything yet (`docs/techdebt/team-roles-slice-one.md`), so a card now would have nothing behind it.
**Date:** 2026-12-19
**Where:** `crates/hq-web/src/teams_api.rs`, `apps/hq-web/src/components/sessions/TeamsStrip.tsx`, `apps/android/app/src/main/kotlin/example/hq/spike/ui/chat/TeamsView.kt`
**Remove when:** a team can be started from a template with a plan to approve (then raise the `ask_owner` card from that step and show it on the team).

- The team card shows each member's own allowance ring on the web read (`quota`), but no total for the team, and the phone sheet does not draw rings per member.
- Stopping ends the running helpers and cancels the in-process runs. It does not remove worktrees or close the team row; the settle pass and the idle close still do that.
- The phone reads teams with the helpers (on each refresh, not on its own timer), so an in-process-only team shows after the next helper sync.
- The phone draws a circle only for a team with a helper at work; the Helpers page lists settled teams too, for two days.
- Not seen on a phone. The Kotlin is compiled and tested by the Android job in CI only.
