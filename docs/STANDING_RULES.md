---
audience: owner
order: 84
summary: "HQ suggests standing rules from what you type, and a rule goes live only when you press Keep."
updated: 2026-12-06
---

# Standing rules

When you tell HQ how you want things done ("use pnpm, not npm", "from now on give dates as
2026-12-05"), HQ can offer to make that a standing rule. Nothing changes until you say yes.

## What HQ does

1. After each turn you typed yourself, HQ reads your own sentences with a fixed set of patterns. No
   model reads them and nothing leaves the device (`hq_memory::rules`, `docs/security/ADOPTION_DATA.md`).
2. A sentence is a rule when it starts like an order ("always", "never", "don't", "avoid", "use X
   instead of Y"), is short, does not point back at the last answer and is not a question.
3. Said as lasting ("always", "never", "from now on", "going forward", "every time"), it is
   suggested at once. Otherwise it is suggested when the same wording comes up on a second day.
   Near duplicates fold into one, and "use X" and "never use X" stay apart.
4. A suggestion raises one inbox item on your devices (never a push, because it holds your words)
   and shows as a row on the Memory card. Ask HQ to "show my rules" and the card appears.
5. **Keep** writes the rule into `_system/STANDING_RULES.md`, a pinned note of its own, as your own
   write. HQ reads it in every chat like any other pin. **Drop** means it is not suggested again.
   Either can be undone from the card. Ten rules is the most, because they all ride in every turn.

`PREFERENCES.md` is never touched. A hand edit of the rules note is replaced the next time a rule is
kept or dropped, so change rules from the card.

## What is never a rule

A paste (over 600 characters, a link or code), anything sensitive (`hq_core::sensitive`), a
secret, an order to a model, and anything about asking, approving, paying, deleting, forwarding or
changing access. Those are decided by approval cards, not by a note HQ reads. Turns HQ started
itself (helpers, drivers, watches) and questions from outside programs are never read, and neither
are Private chats, off the record messages or a paused "Save new notes".

## Did a rule work

After a rule is kept, a later sentence that says it again, or a correction ("too long", "that is
wrong") in the rule's words, counts as a repeat. The weekly adoption digest says, for each rule kept
at least a week ago, whether it was said again: "not said or corrected again since", or "corrected
again 3 times since, so the wording may be off". The same numbers show on the rule's row.

## Not the retired lesson extractor

`LessonExtractor` looked back over finished job runs with a model and weighted what it found by
severity. This reads one typed message with no model, never writes anything HQ reads and waits for
your Keep.

## Where it lives

| What | Path |
|------|------|
| Finding rules, folding, repeats, the note text | `crates/hq-memory/src/rules.rs` |
| The table, the weekly digest lines | `crates/hq-db/src/standing_rules.rs`, `crates/hq-db/sql/194_standing_rules.sql` |
| Reading a typed turn, the inbox item | `crates/hq-agent/src/native_hq/ingest.rs` (`learn_standing_rules`) |
| Keep and Drop on the Memory card | `crates/hq-web/src/settings_cards/rules.rs` |
