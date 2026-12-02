# Open matters can list something already done

**Reason skipped:** closing items needs the fold rules to change, which moves every future summary; the first version keeps the rules as they are.
**Date:** 2026-12-02
**Where:** `crates/hq-agent/src/fold/open_matters.rs`, `crates/hq-agent/src/fold/rules.rs`
**Remove when:** a later fold can close an item an earlier block listed.

The note is built from the `Open objectives:` lines of the active fold blocks, with no model call. A
tier-1 block lists what was open at its own end and cannot see older blocks, so it cannot close an
item an older block listed. Until a tier-2 distill (which keeps only entries no later summary marks
done) absorbs the older block, a finished item stays on the note.

Fix: give the tier-1 summarizer the open items of the newest active block and ask for a `Closed:`
line of refs. `fold_recall` must stay green.
