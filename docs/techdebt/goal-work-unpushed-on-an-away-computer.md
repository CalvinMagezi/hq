# A goal that moves cannot reach work another computer never pushed

**Reason skipped:** HQ can only copy from a computer that answers, and a goal's branch is not copied
anywhere else while its computer is on.
**Date:** 2027-01-02
**Where:** `crates/hq-tools/src/goals/reach.rs`, `crates/hq-tools/src/goals/pass/move_to.rs`
**Remove when:** a goal's branches are kept somewhere that outlives their computer (pushed to the
repository, or mirrored to another computer).

The helper on the new computer is told, and posts blocked when its step needs that work. The same
move also never uses `hq-edge` as a stand-in, which has none of HQ's goal tools.
