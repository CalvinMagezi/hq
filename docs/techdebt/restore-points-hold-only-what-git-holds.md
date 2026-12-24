# A restore point holds only what git does not ignore

**Reason skipped:** a picture is a tree git makes (`git add -A` into a private index). Ignored files, a nested repository's history and very large files are not in it, so no undo could bring them back. The fix is to refuse them before the command (done: such a delete does not run unasked), not to copy them.
**Date:** 2026-12-20
**Where:** `crates/hq-host/src/restore/guard.rs`, `crates/hq-core/src/restore_point.rs` (the limits)
**Remove when:** a real need appears, for example a way back for `rm -rf node_modules`, which a rebuild already answers.

Also left on purpose: a restore point does not keep the index (staged against unstaged), so an undo that moves a branch back leaves the files unstaged. A file comes back byte for byte whatever line endings or filters the repository sets, except with a git older than 2.41 on that computer, which converts it as it would for a commit. Of a file's mode a point keeps only whether it runs, so a deleted file that was closed to other people comes back open to read. A file over 16 MB is never held. `git reset --hard` on a branch nobody else has pulled is the only history rewrite covered, and the old commits stay in git's own reflog besides.

A file the command both made and added to `.gitignore` is not in the second picture, so an undo leaves it where it is and does not name it.

A picture is of the whole working tree, so a point includes whatever else changed in that repository during the command's window (a helper editing a file while a covered build runs). Undoing the command then also puts those changes back, unless they changed again. Points are per command, not per actor.
