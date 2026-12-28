---
audience: owner
order: 80
summary: "Get phone and browser notifications from HQ."
updated: 2026-11-19
---

# Web Push

HQ can send push notifications to the web app on a phone or desktop, so they arrive even
when HQ is closed. HQ itself, and any agent that reaches HQ over MCP, sends one with the
`notify_owner` tool. Approvals waiting on you are pushed too.

Push is off until you turn it on.

## Turning it on

1. In `~/.hq/config.yaml`:

   ```yaml
   web_push:
     enabled: true
     subject: "mailto:admin@example.com"   # how push services can reach you
   ```

   Restart the server (`hq web` or the daemon). On first start it creates a VAPID key at
   `.vault/_data/web_push_vapid.p8`, readable by the owner only.

2. Open HQ in the browser you want notified, go to **Notifications** and press
   **Turn on push**. Allow notifications when the browser asks, then press **Test**.

Each browser or device turns push on for itself. Turning it off on one leaves the others on.

### What it needs

- **HTTPS.** Browsers only offer push to a secure page. A tailnet name such as
  `https://hq.example.ts.net` works, and so does `http://localhost`. Plain HTTP on a LAN
  address does not.
- **iPhone and iPad.** Push works only for HQ added to the Home Screen (Share, then
  Add to Home Screen) on iOS 16.4 or later. Open it from the Home Screen icon, then turn
  push on.
- **Outbound HTTPS from the server** to the push services: `fcm.googleapis.com`
  (Chrome, Edge on Android, most Chromium browsers), `web.push.apple.com` (Safari),
  `updates.push.services.mozilla.com` (Firefox) and `*.notify.windows.com` (Edge on
  Windows). Under `profile: lite` add `web-push` to `lite.allow_egress`, or the server
  refuses to start. `hq doctor --egress` lists it.

## Settings

| Key | Default | Meaning |
|-----|---------|---------|
| `web_push.enabled` | `false` | Turns push on. |
| `web_push.subject` | first `https` entry of `web_allowed_origins`, else `mailto:hq@localhost` | VAPID contact, a `mailto:` or `https:` URL. Apple refuses pushes without a real one, so set it if you use Safari. |
| `web_push.push_all` | `false` | Push every new inbox item. Off: only `notify_owner` items and items waiting on an answer (approvals). |
| `web_push.max_agent_per_hour` | `20` | `notify_owner` calls allowed per rolling hour, across all agents. |
| `web_push.extra_push_hosts` | `[]` | Push services to accept besides the four above. |

## Sending one

From HQ's own chat, a `/watch`, or any MCP client (`hq_call` with `notify_owner`):

```json
{
  "title": "Deploy finished",
  "body": "v1.4 is live on the VPS. Smoke tests passed.",
  "link": "/tasks",
  "dedup_key": "deploy-v1.4",
  "channels": "web"
}
```

- `title` is required, at most 120 characters. The push shows the title only; the body
  stays in the inbox (see "What a push says" below).
- `link` opens a page of the web app on tap: a path such as `/tasks`,
  `/notifications` or `/chat?thread=<id>`. Full URLs are refused, and the service worker
  refuses any other origin too, so a notification can never send you off-site.
- `file` hands over a finished export: a path from the vault root such as
  `Exports/2026-12/report.xlsx` (a spreadsheet, document, slides, PDF, CSV or an image, at most
  50 MB, outside HQ's own `_` and `.` folders; anything else is refused). The inbox item shows an
  open or download button, on the web and on the phone. The push never names the file (see
  "What a push says"), and a tap opens the item inside the app rather than the file's address:
  a browser navigation sends no `Authorization` header, so `/api/vault-asset` would answer 401.
  The app fetches the file with its own sign-in.
- `dedup_key` drops a repeat while an item with the same key is still in the inbox, or
  after you dismissed it. Put the date or version in it for events that recur.
- It never goes to a chat. Telegram and Discord carry chat only, never notifications.

The tool writes the inbox row and nothing else. Every HQ process shares the vault
database, so `hq mcp` (stdio), the `/mcp` endpoint and the daemon can all call it; the web
server picks the row up within a few seconds and pushes it.

## How it works

- `crates/hq-tools/src/notify.rs`: the `notify_owner` tool. It writes a `value_items`
  row with source `agent_notify` and the optional `link`.
- `crates/hq-web/src/web_push/`: the server end.
  - `vapid.rs` holds the P-256 key and signs a short-lived ES256 token per push
    (RFC 8292).
  - `encrypt.rs` encrypts each payload for one browser (RFC 8291, `aes128gcm`), so the
    push service relays it without being able to read it.
  - `mod.rs` is the dispatcher. Every 3 seconds it takes new inbox items (claiming each in
    the database, so two server processes never push it twice), and posts them to every
    subscription that receives that kind (`needs` or `updates`). Items older than an hour are never pushed, so a server that was down
    does not replay a backlog. A subscription the push service reports gone (404 or 410)
    is deleted, and one that fails 5 times in a row is dropped.
  - `api.rs` serves `GET /api/notifications/push` (on/off and the public key) and `POST
    .../subscribe`, `.../unsubscribe` and `.../test`, behind the web token. A subscription
    must point at a known push service over https, so the server never posts to an
    address a client made up.
- `crates/hq-db/src/push_subscriptions.rs` and `sql/088_web_push.sql`: the
  subscriptions table, and the `link` and `pushed_at` columns on `value_items`.
  `sql/111_push_kinds.sql` adds `kinds` (default `needs,updates`) and `details` (default off).

## What a push says

The server builds every push's words, so no browser, old service worker or push service
ever receives an item's content. A push has no buttons: a browser cannot check a screen
lock, so anyone holding the device could press one.

- Something that needs you: "{Helper} needs your OK" (or "HQ needs your OK") and "Open HQ to
  see what it wants to do." A task: "A task needs your OK", never the task's name. A helper
  stuck at a prompt: "A helper is stuck" and "Open HQ to see which one."
- A new sign-in: "A new sign-in to your HQ" and "Open HQ to see it."
- An update, such as `notify_owner`: its title, with no body.
- An item that hands over a file: "A file is ready" and "Open HQ to get it.", whatever its title
  and `details` say, because a title or file name can name a client or a figure. A tap opens that
  item's page in the app.
- With `details` on for a subscription, the body is the item's own first line, at most 120
  characters, never a command.

Tapping opens the item's page. Answer in HQ: the phone app and the web app answer through
`POST /api/notifications/{id}/answer` with the web token and the `X-HQ-Client` header.

The service worker folds a busy lock screen: past the newest five Needs you notifications,
one reads "{N} more waiting for you"; a fourth update within an hour folds them into
"{N} updates from HQ". When a browser subscribes again, or turns a kind back on, each item
of that kind still waiting is pushed to it once.

- `apps/hq-web/src/lib/webPush.ts`, `components/notifications/PushToggle.tsx` and
  `sw.ts`: subscribing in the browser, the toggle, and the service worker's `push`
  handler. On every start the app re-sends its subscription, so the server keeps it after
  a browser rotates it.

## Privacy

The payload (the fixed words above, the link and a tag) is encrypted end to end. Google, Apple,
Mozilla or Microsoft see when a push is sent and roughly how big it is, not what it says.

Deleting `.vault/_data/web_push_vapid.p8` makes a new key on the next start. Every
existing subscription then stops working; each device re-subscribes the next time HQ is
opened on it.

## Troubleshooting

- **Notifications page says push is off on the server:** `web_push.enabled` is not set,
  or the server could not load its key (see the startup log line `web push not enabled`).
- **Test says the push was not delivered:** the error comes from the push service. A 403
  usually means the key changed since the device subscribed: turn push off and on again.
  A connection error means the server cannot reach the push service.
- **Nothing arrives on iPhone:** HQ must be opened from the Home Screen, and
  `web_push.subject` must be set to a real `mailto:` or `https:` address.
- **Chat replies:** a reply to you reaches a closed browser through Web Push, and the phone app
  through its own notice, as one "HQ replied" (see "What notifies you"). If nothing arrives, check
  that the Updates switch is on for that browser and that no other device was showing the chat.

## What notifies you

One rule, so a busy HQ stays quiet. The owner hears from HQ, not from helpers.

| What | Alerts? |
|------|---------|
| A reply to what you typed or said in the main chat | Yes, once, when you are not watching the chat on any device |
| HQ finishes your work after a wait: your approval, a background run, a computer coming back | Yes, as a reply |
| HQ ends a turn with "Needs you:" (a helper stuck that HQ cannot answer, a question) | Yes, as a need |
| HQ proposes a next step on its own and ends the reply with a `Quick replies:` line (the wake after a helper finished) | Yes, as a need. Only the explicit line counts; the app's yes/no guess for a plain question does not. On a turn that only steers a helper or runs a routine, the line counts only when the reply also asks something |
| A decision only you can make (a sign-in, a connector, an approval from a chat turn, a helper block the policy escalated or that nobody else answers) | Yes |
| A task or HQ's own approval that is not a dismiss-only notice | Yes |
| `notify_owner` from your own agents, a due reminder, a reminder you set | Yes |
| A helper's finished turn, exit or progress; HQ's turns that only steer a helper | No, chat history only |
| A helper request its own chat, parent or policy answers (the Inbox's "From helpers") | No, until it is escalated |
| `notify_owner` called by a helper session | No: it lands with the helpers' own traffic |
| The morning brief's notice (`brief_notice`): one line of counts, such as "Morning: 2 decisions, 1 helper failed", raised only when the morning brief holds a decision or a failure | Yes, once a day, held through quiet hours. The brief card itself and its task titles never leave the device |
| Tips, digests, upkeep notes, dismiss-only notices | No, they wait in the Inbox |

This is the same set that counts toward Needs you (`docs/plans/quiet-fleet.md`, "Counting"):
`hq_web::web_push::alerts_owner` decides both, and `GET /api/notifications` tells the phone with
each item's `alert` field, so the phone posts a notice only for those.

### How a burst folds

`crates/hq-web/src/reply_notice.rs` is the one place that decides about replies.

- Each device that shows the chat sends `{"type":"presence","client":<random id>,"looking":true,"chats":[...]}`
  on the socket, again every 20 seconds while it does, and `looking:false` when it stops. `chats` names
  what is on screen: a topic chat's thread id, or `main`. HQ believes
  a device for 45 seconds, so a closed lid or a killed app stops counting by itself. Any device
  showing the chat that was answered means nothing alerts anywhere: the reply is in front of you.
  A web page or the desktop app counts only while its window has focus and was used in the last
  3 minutes, so one left open on a desk does not keep the reply from your phone.
- A reply that ends with an approval card waiting leaves the alert to the card. While Skip
  permissions is on those cards are silent, so the reply alerts.
- Otherwise the replies of a 15 second window fold into one notice, and notices come at most once a
  minute, so replies that arrive meanwhile join the next one: "HQ replied (3)", or "HQ needs you (2)"
  when one of them asks you something.
- The notice from the server has fixed words, never the reply, so a push service never sees it. The phone app
  then reads the newest reply from your own HQ and shows its words in its own notice, on the lock screen and a
  watch too (Settings, Notifications, "Show HQ's replies in notifications", on by default). The app posts it
  whether or not it is open on screen, on its own "HQ's replies" channel, which sounds and pops up. It goes out as a `reply_notice` frame on the socket
  (the phone app and an open page show it) and as one Web Push per browser. Both use the same tag, and
  the push carries a `Topic` so a push service holds only the newest for a device that is offline, for
  one hour at most. Quiet hours drop it: the reply is in the chat.
- The turn_end frame says which kind of turn ended (`for_owner`, `needs_owner`); a turn HQ runs for a
  helper, an `hq_ask` from another agent, and a notice about a helper are never `for_owner`.

No setting was added. The Updates switch on a browser (and the phone's Updates channel) controls the
reply notice (on the phone, the "HQ's replies" channel), and Needs you controls the "needs you" one.

### The three moments

`hq_core::pulse::moments` is how the pulse decides unless the owner picked the daily cards
(`briefs.style: cards`, `docs/BRIEFS.md`). HQ reaches out:

- **When work is done.** Helpers finished since HQ last told you, nothing is running and you have been away for
  20 minutes: one turn says the outcome with a link. It alerts even when it asks nothing. At most 8 in one away stretch.
- **When it is blocked.** The card's own first push, and nothing after it. Neither 30 minutes nor 2 hours
  later is there another. A question with a reversible default is still answered with it as late as before.
- **Once a day.** The morning message (`docs/BRIEFS.md`).

Everything else is silent: tasks that only wait are left for the morning (`left_for_summary` in the
ledger), and there is no "While you were away" card when you come back. During a walk-away nothing is
said, and the summary raised when it or a charter ends counts as "done", so it is not said twice.

### The pulse with the daily cards: what HQ does while you are away

`hq_core::pulse` (pure planner), `hq_db::pulse` (tables `pulse_episodes` and `pulse_ledger`, facts)
and `hq_web::pulse` (the runner, the last step of each driver pass) are HQ's one answer to "the
helpers finished at night and nobody looked".

- You are away when no device is looking and 20 minutes have passed since your last message, answer or
  look (`owner_presence`). Every pass does nothing before that, and does nothing at all while you are
  here or while the pulse is dormant.
- When you are away, no work is live, some work is open (review, blocked, idle in progress, a helper
  finished and unseen) and the picture changed since the last wrap, HQ runs one short turn in the main
  chat (a "wrap", at most 3 per away stretch, only when the model lane has room). The turn writes the
  next step and ends with `Quick replies:` and the steps as buttons, or with exactly `NO_REPLY`, which
  saves nothing and sends nothing.
- A reply that asks you something rides the reply notice above. If it goes unseen HQ repeats it twice
  more, 30 minutes and then 2 hours later, and never inside quiet hours (those tries move to the end of
  them). After the third try it goes dormant: no pushes and no model turns until you come back.
- Questions HQ put on a card (`ask_owner`) ride the same ladder with no wrap turn: the card's own push is
  try 1 (held to the morning in quiet hours), try 2 comes 30 minutes later and try 3 two hours after that,
  each an `ask_nudge` socket frame (`count`, `try`, `last`, `item_ids`) plus one web push in fixed words, and the card's `metadata.ask.nudge` (`{try, last}`, only while it waits) for a phone that only polls the list
  ("HQ needs you"). A card you answer, dismiss or snooze ends the ladder. Only a question the model marked
  `urgency: now` that also names money, access, deletion or publishing may ring once in quiet hours (its
  first push); repeats never do. After the third try, a question with a reversible default (R0, one
  single-choice question, `default_after`) is answered with that default 30 minutes later, and the next turn
  is told that HQ chose it. Any answer, dismissal or snooze from a phone or browser counts as you being here.
- When you come back after a dormant stretch you get one "While you were away" card with counts only.
- Every wake, every notice and every stretch of silence is a row in `pulse_ledger` (one row per change
  of reason, kept 30 days). `_system/HEARTBEAT.md` shows the state and the last five rows under
  `## Pulse`.
- The return card has its own cap, outside the daily nudge budget, like the briefs.

## Who a push is for

A push is sent only for items whose audience is the owner (`hq_db::inbox_prefs::audience`, see
`docs/security/OWNER_APPROVAL.md`). Helper and agent traffic is never pushed, including when
`push_all` is on.

## Quiet hours and the daily budget

```yaml
web_push:
  quiet_hours_utc: "22:00-07:00"   # nothing is pushed in this window (UTC, wraps midnight); unset: none
  non_urgent_per_day: 5            # pushes a day for items that are not urgent
```

Urgent items are approvals, `notify_owner` messages, due reminders and reminders you set (`docs/REMINDERS.md`). They are not limited by the
budget; during quiet hours they wait and go out when the period ends. Everything else folds into at
most one push an hour and stops at `non_urgent_per_day`. What is folded or over budget stays in the
inbox and on the badge. Push is off by default (`web_push.enabled`).
