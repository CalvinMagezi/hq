# Offers: Later, a remembered Not now, and cooldowns

Server side of the proactive layer (`crates/hq-db/src/offers.rs`, `crates/hq-web/src/offers_api.rs`,
`crates/hq-tools/src/capabilities/`, migration 128). Everything here is adoption data: it stays on
the device and no model is ever told any of it (`docs/security/ADOPTION_DATA.md`, guarded by
`crates/hq-tools/tests/adoption_stays_local.rs`).

## Answers to an offer

`POST /api/offers/answer { message_id, answer }` takes `yes`, `not_now`, `later` or `scheduled`
(with `at`, next steps only). The answered offer leaves the reply's saved copy; 404 when that reply
has no open offer.

- **Later** parks the offer (`offer_later`) and leaves one quiet inbox item: source
  `scheduled_offer` (device-only, so never web-pushed), kind `fyi`, not owner-only, titled "Still
  want to {what it does}?". The item and the parking row are written in one transaction; if the
  item cannot be written the offer stays open (500) and a retry works.
  That item is the one resurfacing. It carries the action `open` (label "Bring it back", in
  `metadata.extra.open_label`) next to `dismiss`: `actions` is `["open","dismiss"]` for these items
  only. `POST /api/notifications/{id}/action {action:"open"}` engages the item and brings the
  offer back to the end of its chat at once (`open` on any other item is a 400). The daemon task
  `scheduled-offers` settles the same thing every minute as a fallback. Dismissing the item, or
  letting it expire (7 days), drops the offer. A client without the `open` button never brings the
  offer back. There is no second resurfacing: whoever deletes the parking row owns the return.
- An offer that came back (from Later or a schedule) carries `later_used: true` in `meta.offer`.
  Clients hide the Later button on it, and `later` on it is a 409. It can still be answered Yes
  or Not now.
- A returned offer is dropped, not shown, if its type has since been hidden, paused or set to
  Never. Its inbox item is settled either way.
- Answering a Later offer from the chat instead: `POST /api/offers/later/open { message_id }` was
  removed (nothing called it).

## Not now, per type

A type is an offer kind (`dated_todo`, `next_look_up`) or, for a pill, a capability id from
`capabilities.yaml`. `hq_db::offers::KIND_CAPABILITY` maps each kind to its capability (a test in
`hq-tools` keeps it in step with the detectors and next steps). Answers are kept under the
capability id, so Not now, Never or Fewer on either side applies to both, and the summary has one
row per type. An id that maps to nothing and is not in the catalog is a 400.

| Rule | Value | Constant |
|------|-------|----------|
| One Not now hides the type | 7 days | `NOT_NOW_HIDE_SECS` |
| Not nows in a row that pause it | 3 (a Yes resets the run) | `NOT_NOW_RUN_TO_PAUSE` |
| The pause | 30 days, then the count starts again | `PAUSE_SECS` |
| Fewer like this | a Not now hides twice as long, for 30 days | `FEWER_SECS`, `FEWER_FACTOR` |
| Never show | until a Clear | `offer_type_memory.never` |

A later Not now (an older open offer answered after a pause started) never shortens a longer
hide. The 30-day pause is not doubled by Fewer.

`POST /api/offers/never { type }` and `POST /api/offers/fewer { type }` set the last two; an
unknown type is a 400. Pills for a hidden or never type drop out of `GET /api/capabilities`
suggestions (the capability is still listed).

## Cooldowns

`hq_tools::capabilities::offers::may_offer` runs before any choosing: no offer in a voice turn
(`source: voice` or a client id starting `voice-`), none while an owner approval is pending in the
thread, none after a failed turn, and at most two an hour (`MAX_OFFERS_PER_HOUR`). One offer per
reply is the shape of the chooser. The older spacing (a day between any two, three days for the
same type, `ANY_OFFER_GAP_SECS` and `SAME_OFFER_GAP_SECS`) still applies on top and is the calm
default. Offers that come back from Later or a schedule are marked `resurfaced` in `offer_log` and
count toward neither the hourly cap nor that spacing, so a returned offer never blocks a fresh one.
The ws turn skips the chooser altogether when the turn failed.

## Settings

`GET /api/offers/summary` returns, per type, `shown`, `tapped` (yes), `not_now`, `later` and
`never` for the last 30 days, with the type's catalog wording as `says`. `POST /api/offers/clear`
deletes the memory, parked Later offers and scheduled steps, and stamps every log row
`cleared_at`: they stop counting in the summary and in Not now counts, but keep feeding the pacing
(hourly cap, days between offers). An offer still open under a reply keeps working. A scheduled
step counts as a Yes in the summary; Later is its own count.

## Pills

`GET /api/capabilities` returns at most 3 suggestions, untried first. `says` and `example` in
`capabilities.yaml` are at most 40 characters; a test fails on longer ones.

## "Now" suggestions

`GET /api/suggestions/now` (`crates/hq-web/src/now_api.rs`, ranker in
`hq_tools::capabilities::now`) is what the apps show while the chat is idle: at most two lines from
what is pending. It is not an offer under a reply and does not count against the hourly cap or the
days between offers.

| Kind | Comes from | Says |
|---|---|---|
| `now_due` | the owner's open tasks due or overdue (made in HQ's chat or assigned to `owner`; tomorrow's from 17:00) | one task by name, or a count |
| `now_waiting` | blocked or in-review tasks that wait on the owner | one task by name, or a count |
| `now_topic` | with Topics on: one live topic of the main chat that has been quiet 2 to 21 days, has at least 3 messages and (for an initiative topic) an initiative that still has an open task; only a name a model may see (`hq_db::topics::trust`), never an HQ-made one; key `topic:<id>`; a tap counts as activity in the topic (`hq_db::topics::quiet::touch`) | "Pick up: <topic name>" |
| `now_matter` | the open matters note's entries, 1 to 30 days old, not already covered by a task or topic above | "Pick up: ..." |
| `now_backup` | no backup set up, none written yet, or the newest more than 2 days old (`hq_backup::health`); one key a week (`backup:<ISO week>`), after tasks and before matters | "No backup is set up", "Last backup 5 days ago" |
| `now_review` | five or more tasks in review, whoever they are assigned to, read from the task table alone (`hq_db::tasks::review_queue`); says how many would pass when the newest live sweep plan put them in its `passed` bucket and they still wait, otherwise only the count; one key a week (`review:<ISO week>`), after the backup row and before topics; a tap asks HQ to go through the queue and change nothing | "811 to review, 603 would pass", "811 tasks wait for review" |

Nothing is suggested before 06:00 or from 22:00 in the owner's zone, or when nothing is pending.
`POST /api/suggestions/now/answer { key, kind, answer }` takes `tapped`, `dismissed`, or (open matters only) `done`. The rows
live in `offer_log` as `now:<key>:<day>` with `resurfaced = 1` (which the pacing ignores), so there
is no new table. `hq_db::now_suggestions::blocked` turns them into rules: tapped stays away 2 days,
dismissed 3 days, shown on 3 different days of a week with no answer stays away for the week, and a
kind dismissed 3 times in two weeks with no tap stops until the dismissals age out. Never show and
Fewer like this (`/api/offers/never`, `/api/offers/fewer`) accept the kinds above.

`done` closes an open matter for good: one row `now:<matter key>:done`, outside the two-week window
and untouched by a Clear of the offer choices. The open matters note skips such matters when it is
rebuilt (`hq_agent::fold::open_matters::write`), so a summary that lists the item again does not
bring it back. The matter's key is its asking message ref (`matter:m:1a2b3c4d`), or its first 60
characters when the summary gave no ref (`hq_db::now_suggestions::matter_key`).
