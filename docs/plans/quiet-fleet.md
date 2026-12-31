# Quiet fleet: the Inbox without helper noise

Status: server half built (this change). The phone and web screens follow.

## Problem

Helper sessions filled the Inbox: a Needs you item for every prompt an agent or a command
policy could already answer, a notice for every finished session, and requests from sessions
that ended days ago that never went away. A person cannot catch up on 160 items, so the ones
only they can decide were lost among them.

## Rules

1. **Fleet-owned means quiet.** A session has someone else answering for it when it has a
   command policy, a chat that drives or watches it, a parent session (which covers a team) or
   a linked task. A block from such a session makes no item until `inbox.fleet.grace_minutes`
   (15) have passed unanswered. Then it makes one item, not one per sweep
   (`raise_unanswered`, once per block).
2. **Owner-only decisions are never quiet.** A sign-in request, a connector approval, an owner
   approval from a chat turn, a block the command policy escalated, a prompt that would lose
   work and a proposal from the owner's own agents carry `owner_only`. The runtime sets it; no
   tool argument can. Only owner-only items count on the phone badge.
3. **Standing rule `inbox.fleet.helper_policy`:**
   * `nothing` (default): agents and policies handle helper prompts. A prompt nobody answered
     in time reaches the owner after the grace, as a helper item. Escalations come at once.
   * `loses_work`: also at once, and owner-only, for a prompt that would lose work.
   * `everything`: today's behaviour, every prompt at once and owner-only.
   Sessions nobody else answers for (started by hand, no policy, no chat) always ask at once.
   * **The helper desk** (`crates/hq-web/src/session_driver/desk.rs`). HQ answers a blocked helper
     that no chat or lead is answering, after 45 seconds (5 minutes for one an outside agent
     started). A model with no tools picks a one-time answer, turns the dialog down, or waits. What
     only the owner may allow, and what it cannot settle, becomes one question card
     (`helper_asks.rs`) whose answer is passed to the helper. A helper a chat drives gets the card
     only if it is still blocked after 10 minutes. While the desk has a block, the supervisor raises
     nothing for it. The owner never has to open a helper's screen.

4. **Fleet digest.** A finished or stopped helper no longer gets its own Fyi. One item per local
   day (source `fleet-digest`, dedup key `fleet-digest-<YYYY-MM-DD>`) is rewritten in place:
   "7 helpers finished today", "5 ready to check, 2 stopped". Counts come from the session event
   log and the linked task's status. The source is in `DEVICE_ONLY_SOURCES`, so it is never
   pushed. A failed exit (non-zero code) and an exit that left its task blocked stay individual.
   Off with `inbox.fleet.digest: false`.
5. **Tidy, not delete.** `hq_db::inbox_tidy::tidy` moves to `expired` (reason `auto_tidy:<rule>`,
   with a timestamp):
   * helper action items whose session ended, was stopped, is gone, or has been unreachable for
     over an hour (`session_ended`, `unreachable`), or that are older than `ttl_hours`
     (`older_than_ttl`);
   * sign-ins older than `signin_ttl_hours` (`signin_ttl`);
   * helper Fyi notices older than 24 hours (`folded_into_digest`; the digest already counts them).
   An owner-only helper item expires only when its session is gone or ended, never by age or
   silence (sign-ins past their TTL are the one exception). An exit that left its task blocked is
   retired by age only. The unreachable rule runs only after the supervisor has swept in this
   process, and the daily task starts 30 minutes after the daemon. A day's digest expires after 2
   days. A restored item is never tidied again.
6. **Restore.** `hq_db::inbox_tidy::restore_expired(db, since)` and `hq inbox restore --since 1d`
   bring items back (30 days at most). One item comes back with Restore in Activity
   (`POST /api/notifications/{id}/restore`, `restore_expired_item`).
7. **Everything else that asks for an answer** is judged by `hq_db::inbox_clear::judge`, the one
   rule the tidy and HQ's `inbox_clear` tool share:
   * `request_expired`: its own `expires_at` passed (an approval nothing can accept any more). The
     queue only expired `pending` and `routed` rows, so a card the phone had shown (`delivered`)
     kept counting forever;
   * `session_ended`, now for every key about a session (`session-stalled-`,
     `session-error-screen-`, `session-reported-blocked-` were not recognised before, so an owner-only
     report from a helper that had since ended was never retired);
   * `task_settled`: `task-review-<id>` or `task-exception-<id>` whose task is finished (a review: no
     longer waiting for review), shelved, archived or gone;
   * `stale_notice`: a look-only notice (`NOTICE_KEYS`) older than 3 days;
   * `stale`: any request that is not the owner's to decide, older than 7 days.
   Never cleared by age: owner-only items, proposals, exact-call approvals (`owner_approvals`),
   sources that ask for a sign-in, the connector, access, helper setup, a publish or merge,
   spending (`budget`) or a skill change, a helper's exit that left its task blocked, and an item
   the owner restored.
8. **HQ clears at the owner's chat.** The `inbox_clear` tool (`hq-tools/src/inbox_clear.rs`):
   `review` lists what waits with a verdict, `clear` takes ids and a one-line note, `sweep` is the
   same rules over everything (a dry run unless `dry_run=false`), `restore` undoes. A clear stores
   `expired_reason = hq_cleared:<rule>: <note>`, which Activity shows under "No longer waiting". HQ
   may clear a young request that is not the owner's (`hq_judged`); a protected one is refused. The
   tool is closed to helpers and to background turns. The first daily tidy after an update is the
   one-off sweep of the backlog.

## Surfaces

* Daemon task `inbox-tidy`, daily, off with `daemon.inbox_tidy: false`.
* `hq inbox tidy [--dry-run|--apply] [--json]`: a dry run is the default and prints counts by
  source, kind and rule, never text. `hq inbox restore --since <30m|12h|7d>`.
* `GET /api/notifications` adds, per item, `owner_only`, `source_group` (`you`, `helpers`,
  `system`) and `expired_reason`, and, in the response, `needs_you_owner_only`,
  `needs_you_helpers` and `expired_count`. Nothing existing changed.
* Migration 125 adds `value_items.owner_only`, `expired_reason`, `expired_at`, `restored_at`.

## Counting (web and phone)

`pending_approvals_count` and `needs_you_owner_only` are the same number: waiting decisions that are
not a helper's own traffic. A helper request (`source_group` `helpers`) that is not `owner_only` is
counted in `needs_you_helpers` and listed in the "From helpers" row, never in the badge, the header
pill or the Needs you tab. The list cut keeps every counted request however many newer items there are.

## Not in this change

The catch-up card, the helper group row, the digest row, the badge switch and the Settings page
for the standing rule are client work. A "Clear old" button needs a route that runs the tidy
for the owner; until it exists, `hq inbox tidy --apply` and the daily task do that work.
