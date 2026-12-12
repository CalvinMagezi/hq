# Job card pushes are checked against github.com addresses only

**Reason skipped:** `hq_core::publish_check::repo_slug_of_url` and the publish path read `<owner>/<repo>` slugs, which is all HQ publishes to today. The card's check builds the observed address as `https://github.com/<repo>`.
**Date:** 2026-12-12
**Where:** `crates/hq-core/src/job_card.rs` (`allows_push`)
**Remove when:** publishing supports another host; the observed address then comes from the host's report instead of being rebuilt.
