# A job card's spend limit is a count of helpers, not money

**Reason skipped:** HQ does not meter what one helper spends. Lane quotas read what is left of an allowance per lane, not per session, so a dollar cap cannot be enforced in code today.
**Date:** 2026-12-12
**Where:** `crates/hq-core/src/job_card.rs` (`MAX_HELPERS`), `crates/hq-db/src/job_cards.rs` (`link_session`)
**Remove when:** a per-session cost sample exists (see `hq_db::lane_quota_samples`); then the card gets a `spend_cap` that the sweep checks next to the time limit.

The card caps how many helpers it may start, checked in one transaction so two starts at once cannot
pass the cap together. A helper that burns a lane's allowance faster than expected is stopped only by
the time limit and by the owner.
