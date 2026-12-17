# The merge step only sees pull requests a chat watches

**Reason skipped:** the pipeline's merge step needs a chat to tell and a computer to read with, and the only record of both is the pull request's CI watch row. A pull request opened another way (by hand, by an older build) is not completed on merge.
**Date:** 2026-12-18
**Where:** `crates/hq-web/src/session_driver/pipeline/merged.rs`
**Remove when:** the task, thread and computer of a pull request are read from the task's own links, not from the watch.

A closed, unmerged pull request is left alone on purpose. Each pull request is read at most every five minutes and four per pass.
