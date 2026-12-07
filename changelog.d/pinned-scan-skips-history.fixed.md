**Old versions of HQ's own notes no longer ride in every message.** HQ keeps each earlier version of
its identity note under `_system/history/`, and every copy still said
`pinned: true`, so the scan for pinned notes loaded each one into the prompt beside the note itself,
up to the ten-note cap. The scan now walks past `_system/history/`: on a fresh vault that is about
1.2 KB less in every request, and more with each version kept.
