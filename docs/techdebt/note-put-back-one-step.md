# Put it back reaches one change back, and only the phone has it

**Reason skipped:** the slice used the routes HQ already had (`/api/note/version`, `/api/note/restore-version`), which keep
only the text HQ's last change replaced.
**Date:** 2026-12-23
**Where:** `apps/android/app/src/main/kotlin/example/hq/spike/ui/notes/NotesAbout.kt`, `crates/hq-web/src/note_undo.rs`

`hq_db::note_versions` keeps the text of up to 20 versions per note, but no route offers them to the owner. Restoring any of
them needs a route that reads that table. The web's About this note lists versions and has no Put it back.
