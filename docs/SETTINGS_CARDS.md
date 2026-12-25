---
audience: build
order: 60
summary: "How HQ shows a settings card in the chat and how a tap on it changes one setting."
updated: 2026-12-05
---

# Settings cards

Preferences change through cards under HQ's reply, shown when the owner asks ("turn off the weekly
digest", "what can I change?"). The Settings screen keeps what must work when HQ cannot answer,
anything that holds a secret and anything that widens what HQ may do. There is one long chat, so a
card is never tied to a chat: it reads and writes HQ's own state, whichever message it sits under.

Design: the vault note `Settings-In-Chat-and-Devices-Build-Brief-2026-12-05`.

## The contract

1. HQ calls `settings_show` with a card id (`hq_core::settings_cards::Card`). With no id it returns
   the list of cards ("what can I change?"). The tool writes nothing and takes no value.
2. The web layer sees the result on `ToolEnd` (`hq_tools::settings_show::cards_in_result`) and saves
   the ids as `meta.settings_cards` on the reply. Only this tool's own result counts, at most
   `MAX_PER_REPLY` per reply, none on a stopped reply.
3. The app asks `GET /api/settings/cards/{id}` and draws what comes back natively: rows with a
   switch, a short choice or a stepper, each with its current value. The model supplies no label,
   option, value or link.
4. A tap calls `POST /api/settings/cards/{id}` with `{key, value, expect?}`. The tap is the
   approval, so there is no second card. The server checks the value against the row itself.
5. The answer carries the card again, one summary line and an `undo` (`{key, value, expect}`). The
   card collapses to the line with Undo. Undo is the same call with the old value and the new value
   as `expect`.
6. `expect` is what the card believed the row held. If the row has moved on the answer is 409
   `{error: "changed", card}` and nothing is written. That is how an old card, or an Undo from last
   week, re-reads before it applies.

## The cards

`model` (which model runs), `switches` (the weekly digests, tips and nudges), `memory` (save new
notes, tidy with a model, how notes are brought up, and one row per standing rule HQ suggested or the
owner kept: Not yet, Keep or Drop, `docs/STANDING_RULES.md`), `topics` (on or off, the router, fold and
settle timings), `notifications` (a pause, quiet hours, and which kinds of update reach the phone), `briefs` (the
morning, midday and evening briefs: each one's time or off, overnight suggestions, a line on a quiet
day; `docs/BRIEFS.md`) and `spending` (lower a limit). Every row but spending is a `config_edit` key or an owner preference, so
a card offers nothing the chat tool could not change. Spending is lower-only: its stepper stops at the
limit it was read with, a lowered limit has no Undo (that would be a raise), and raising a limit is
done on the Spending page, which asks for the screen lock. Quiet hours are one owner answer (`notify.quiet_hours`, in the owner's own time, `off` or a window; "Standard" means no answer, so the config file's `web_push.quiet_hours_utc` and `reminders.quiet_hours` decide). The push gate and the reminder follow-ups read it each time, so it applies with no restart. A reminder set for a time rings whatever the hours.

Left out on purpose: a time zone control (the phone seeds it and the row above names it), a share target preference (none exists on the phone), raising a spending limit (needs the screen lock, which stays on the Spending page) and a web Devices card (the web cannot scan).

## Rules

- `settings_show` is in `hq_core::self_management::TOOLS` as a read, withheld on every turn nobody
  typed (automated, helper, outside). It is in the owner's chat only, never the MCP server.
- The routes are owner routes behind the same sign-in as the Settings pages. No tool a model can
  call reaches them.
- Keys and tokens are entered in Settings, never in a card. A card holds no secret.
- Every card has a `more` link to the Settings page for what it does not show. No dead ends.
- A card with `Home::Device` is drawn by the app: the server names it and the card routes answer
  404 for it. The calendar card is a preference only the phone holds. The signature card is a pad
  to sign on, saved through `/api/signature` (`docs/PDF_FORMS.md`); `pdf_sign` may put it up when
  nothing is saved.
- With no working model the app opens the model and key surfaces by itself; it does not wait for a
  card the model cannot write.

## Adding a card

Add a variant to `Card` (id, title, what, home, more link), one module under
`crates/hq-web/src/settings_cards/` with `view` and `apply`, and a line in its two `match`es. Rows
come from HQ's own state. A new `config_edit` key or owner pref is a security decision, as it is
for the chat tool.
