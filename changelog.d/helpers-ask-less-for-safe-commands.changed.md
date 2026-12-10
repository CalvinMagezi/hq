**Helpers stop asking you about safe commands.** The built-in `builder` command policy now lets
through `cd`, `cargo nextest`, `cargo doc`, `bun run build` and its siblings, `git merge`,
`git cherry-pick`, `git pull`, read-only `gh pr`, `run` and `issue` looks, and `mkdir`, `touch`,
`cp` and `mv` on paths inside the helper's own folder. Installing code, talking to other machines,
inline scripts and anything outside the folder still reach you. `harness_session_stats` now breaks
the dialogs left to you down by kind and reason, so the next safe kind can be read off it.
