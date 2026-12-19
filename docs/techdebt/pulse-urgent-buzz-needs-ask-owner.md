# The pulse cannot yet buzz once in sleep hours for an urgent ask

**Reason skipped:** the planner (`hq_core::pulse`, `Episode.urgent`, `Action::Outreach.buzz_in_sleep`) supports one sleep-hour buzz for an urgent money, security or data-loss ask, but nothing marks a reply as urgent until the `ask_owner` tool lands (separate thread). Without it the runner always holds tries inside quiet hours.
**Date:** 2026-12-19
**Where:** `crates/hq-web/src/pulse.rs` (`act`, Outreach branch), `crates/hq-core/src/pulse.rs`
**Remove when:** `ask_owner` carries an urgent flag and the runner copies it to `Episode.urgent` when a wrap or a card settles.
