---
audience: owner
order: 85
summary: "Watches: HQ waits for a web page, new mail in Zoho or another connected app, a computer, a note, a text or a password left in a file, and tells you, with no model call while it waits."
updated: 2026-12-27
---

# Watches

A watch waits for something so you need not keep checking. You ask in the chat ("tell me when the school posts the term
dates", "say if the invoice is not answered by Friday"), HQ keeps looking on its own clock, and when it happens a message
lands in your chat and on your phone. No model is called while it waits, so waiting costs nothing but the look itself.

## What it can watch

| Kind | Waits for | Looks | Where it is seen |
|---|---|---|---|
| `page` | a web page changing, or words appearing or going | hourly (10 min at most often) | HQ |
| `site` | a site going down, and coming back | every 10 min | HQ |
| `mail` | new Gmail matching a search (Gmail only) | every 10 min | HQ, through a connected computer with `gws` |
| `connected` | something new in a connected app: Zoho mail, or any other `remote_mcp` server, or your Google sign-in | every 10 min | HQ itself |
| `computer` | a computer becoming reachable, or not | every 3 min | HQ |
| `note` | a note or folder in the vault changing | every minute | HQ |
| `passwords` | a password or key left in a file in a folder on a computer, new ones only | daily (6 hours at most often) | HQ, through that computer |
| `sms` | a text from a sender, with some words, or naming a sum or more | as it arrives | the phone |
| `notification` | an app's notification | as it arrives | the phone |
| `battery` | low battery, charger in or out | as it changes | the phone |

A watch fires once unless you ask it to repeat (a site or passwords watch repeats). It ends after 30 days unless you say
otherwise (180 at most, which is what a passwords watch gets), and HQ says when one ends without happening. A passwords watch needs a folder it can go
through in one look (about half a minute): a larger one is refused, and one that grows too large is said. "By Friday at 16:00" also tells you if it has not happened by then. A
page or site HQ could not check for a day is said once.

A `connected` watch repeats one call that lists things (the inbox, the open tickets) and fires when an id shows up that
it had not seen. Only a call HQ could make without asking you is repeated, checked at every look, so it can never send,
change or delete. It keeps the ids and nothing else: no subject or sender reaches the notification.

A plain ring at a time is a [reminder](REMINDERS.md). Waiting for CI is `pr_watch`. A prompt the model runs on a schedule is a
[routine](ROUTINES.md).

## Doing something when it happens

You can give a watch words to act on ("then add it to the expenses sheet"). When it fires, HQ starts one turn with your words, in
the main chat, or in the topic chat where you set it up (the line about it lands there too). If the chat had read outside text (a web page, a mail) when you set it up, HQ asks you with a card first,
because that text could be what asked for the action. For a phone watch the turn is told that the message stays on your
phone, so it cannot use its words.

## Watches the phone sees

Texts and app notifications are matched on the phone. HQ sends the phone the rule (a sender, some words, a sum) and the phone
sends back one thing: the id of the watch that happened.

- The first time, the phone asks you to **Turn on** the watch. Until you tap, nothing is read. HQ cannot turn it on for you.
- The words show in a notification on the phone, hidden on the lock screen. They are not stored, not sent and not shown to a
  model.
- Banking, money and password apps are never read through notifications. Use a text message watch for mobile money.
- A sum of money is read from the message ("UGX 150,000", "5,000/=", "$70"). Balances and fees are left out.
- Text watches need the SMS permission, app watches need notification access. Settings, **Watches** asks for whichever is
  missing.
- The phone's own HQ and a server HQ you signed this phone in to are both asked, so a watch made on either reaches the phone.
  The server is asked every 15 minutes, so a new watch there can take that long to reach the phone.

## Seeing and stopping them

The **Work** screen, on the phone and on the web, lists under **Watching** everything HQ is waiting on or running by
itself: watches, pull request checks, routines and the timed watches of a Telegram or Discord chat. Each has a Stop (a
routine has Pause, and the chat can resume it). You can also ask in the chat ("what are you watching?", "stop watching
the school page"), or open Settings, **Watches** on the phone.
**Stop everything** ends every watch.
