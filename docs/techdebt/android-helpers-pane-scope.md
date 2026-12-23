# The Helpers pane in the Needs-you sheet lists the agents one chat watches, and the update chips sort on the phone

**Reason skipped:** the Helpers tab of the sheet shows the agents the open chat watches, with their state and a way to stop watching (HQ drives each helper it starts, so there is no switch). The web adds a section for the sub-agent helpers HQ started in that chat. The phone has no list of those runs, so the section is left out rather than guessed. The rest of the helpers (every coding tool on every machine) stay on the Helpers screen, one tap away from the door at the foot of the pane.
**Date:** 2026-12-03
**Where:** `apps/android/app/src/main/kotlin/example/hq/spike/ui/inbox/WorkPanes.kt`, `apps/android/app/src/main/kotlin/example/hq/spike/ui/inbox/UpdateFilter.kt`
**Remove when:** HQ sends the sub-agent helper runs of a chat to the phone, and a kind for each update (task, helper or HQ) so the chips no longer have to work it out.

The chips All, Tasks, Helpers and HQ read the same three facts the web reads: the source that wrote the update, the screen it links to, and a question a helper asked. Both screens therefore give the same counts. An HQ that sends none of the three puts every update under HQ, never under a wrong chip. All four chips have a source on the phone, so none was left out.

The pane reads the watched agents once when it opens and again when HQ says the list changed. It does not poll while it is open the way the agents sheet in the chat does, so a status that changes while the pane is open shows after the next change HQ reports.
