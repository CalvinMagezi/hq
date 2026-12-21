---
audience: owner
order: 5
summary: "Set daily, weekly or monthly limits on what HQ spends with your AI service, and see how much is left."
updated: 2026-11-19
---

# Spending and limits

HQ uses an AI service on your account, so you pay that service for what you ask. Two limits keep this in your hands: one at the service, and one inside HQ.

## At the service

When you make a key, set a spending cap or an expiry on it if the service lets you. This limit works even if something goes wrong on your side, so set it first. See [First run](FIRST_RUN.md) for the links to each service.

## Inside HQ

Open the **Spending** page in the web app. A limit has three parts:

- **What it covers.** All AI spending, one service only, one model only, or spending from one place, such as a particular chat app.
- **How often.** Each day, each week or each month. Limits reset at midnight UTC, and the page shows what time that is where you are.
- **What happens at the limit.** HQ either stops using AI until the limit resets, or it tells you and carries on. You can also set a warning point before the limit.

A small chip in the app shows how much of your limit is used, for example "Spending limit: $0.40 of $1.00 today". The Spending page shows what you have spent so far and how far along you are: within the limit, past your warning point, or limit reached, with the time until it resets.

On the phone, **Settings**, then **Spending limits**, shows your budgets, a forecast for the month and how much mobile data HQ has used. Changing a limit is in the web app for now.

## Chats are not capped per message

There is no separate cap on a single message you type. The limits you set in Settings still apply to everything.

## Unattended runs have no dollar stop

A run nobody is typing into (a watch, a routine, a question a tool asked, a helper HQ drives) used to stop at
$0.50 of model spend. That stop is gone by default, because it cut off real work while you were away. What bounds
these runs now:

- **The allowance of the lane they draw on.** A helper whose lane has no allowance left is held until the window
  resets or HQ hands the work to another lane. See [Lane quotas](LANE_QUOTAS.md).
- **Your limits in Settings**, above, which still apply to everything.
- **A runaway guard in tokens**, `budget.runaway_tokens` (default 25,000,000 in and out over one run, 0 turns it
  off). It is there to stop a loop, not to ration work: a healthy long job stays well under it.

If you want a dollar stop back, set `budget.session_cap_usd` in the config (for example `0.50`). It then applies to
unattended and tool-asked runs again, and never to you typing in chat.

## If HQ stops answering at the limit

HQ says the limit was reached. Raise the limit or wait for the reset. Your Vault and tasks keep working, because they do not use the AI service.
