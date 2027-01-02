# Helpers under a job card or charter still report into the main chat

**Reason skipped:** a card or charter is looked up by the chat that holds it. Moving its helpers to a
job would leave them outside what the owner approved, and letting a job read the main chat's card
would also widen what other jobs may do, which is the owner's call.
**Date:** 2027-01-02
**Where:** `crates/hq-web/src/ws/worker.rs` (`holds_authority`)
**Remove when:** a card or charter moves with the work it was approved for, or a job is allowed to
use its home chat's.
