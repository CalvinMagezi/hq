---
audience: start
order: 85
summary: "When HQ stops to ask you, what it is asking, and how to answer without worrying."
updated: 2026-12-20
---

# What HQ asks you, and why

HQ can read and write your Vault and your tasks without asking. Anything that reaches outside them waits for you. That is the whole rule, and this page explains what it looks like.

## Where the question appears

As a card in **Needs you** (the count beside "HQ" at the top of the chat), and in the chat where HQ asked. The card says exactly what HQ wants to do. On the phone you also get a notification with the same buttons, and in the web app a push if you turned them on. Nothing happens until you answer.

A chat never ends in "run it yourself". When a rule stops a call, such as a command that opens a network connection after the chat read a web page, the call waits for you on a card that says why it is there and shows the exact call. One yes runs it once. Your SSH and cloud keys and HQ's own config stay closed either way.

## When HQ has a question for you

Sometimes HQ is not asking permission but asking what you want: the goal is unclear, there are two ways to go, or helpers finished and it wants to know what comes next. That is a **question card**: one to three questions, two to four options each, HQ's own pick marked as recommended and a line saying what each option does. **Other** is always there, so you can type your own answer. A question never stops the work. If you do not answer within a minute, HQ parks it and carries on with everything that does not depend on it, and when you answer, HQ picks the job up again with your words. **Not now** sets the question aside for a few hours, and dismissing it tells HQ you chose not to answer (it will not ask again in other words). An answer to a question is only information: it never approves anything else, and a risky step still asks for its own card.

## What waits for you

In plain words, HQ asks before it:

- runs a command or changes a file on a computer (`host_run` shows the computer, the folder and every word of the command). Two kinds run without a card: a plain look at files or git history, such as `ls`, `git status` or `git log`, and a git, build or test command inside one of your work folders (`agent_host.host_run_unasked_in_work_folders`). Installs, scripts, `cargo run` and anything outside a work folder ask, unless a charter covers them (a workspace build in a charter's folder);
- types into a terminal it keeps open on one of your computers (`host_terminal`), for work such as a shell on a plugged-in phone. The card shows the exact text, and you can allow typing in that one terminal for 8 hours. A line that deletes, sends something out, needs `sudo` or cannot be undone still asks, as far as HQ can tell from its words;
- replaces a file on one of your computers, or puts one where programs and settings live (`host_file`). A new file in an ordinary folder of yours does not ask, unless the chat has just read text from outside your computers;
- starts a coding helper in a chat that read outside text this turn, or with its sandbox lifted (a clean chat starts one with no card), or sends something to another machine or agent;
- changes HQ's own settings, or installs an update;
- commits to git, opens a pull request or merges one (`pr_merge` shows what GitHub reports about each pull request first);
- uses your other accounts, such as Google, or a tool from a connected server;
- exports a note to a place on disk;
- changes or deletes an event on your phone's calendar. This one always asks, even in a clean chat, and the card shows the event and the change.

HQ looks before it asks: when a computer is off or locked, or a program is missing, there is no card, and HQ tries another way or tells you what is in the way. A yes you gave just before a computer went off is kept for a day, so HQ does not ask again for the same step once it is back.

The card shows the exact tool and the exact details, and your answer covers that one request only. Approving one thing never approves the next.

While walk-away mode is on, none of these cards appear. HQ does the ordinary work by itself, sets aside what it may not do alone, and shows it as one list when the time ends. See `docs/WALK_AWAY.md`.

## One yes for a piece of work

For a long piece of work you can say yes once, to a **charter**: the goal, the folders and
repositories it may touch, and how long it lasts. Inside that, edits, commits and `hq/`
branches go ahead with no card. A command on a computer that is not a plain look or a git, build or
test command in a work folder still asks, even inside a charter (see `docs/WALK_AWAY.md`). A charter never covers merging (you tap Merge on the pull request),
spending, sending as you, your keys, HQ's own settings or your phone, and Stop everything ends it.
See `docs/security/CHARTERS.md`.

## How to answer

- **Allow once** lets that one request run.
- Declining stops it, and HQ says that nothing ran.
- Leaving it alone is safe. An unanswered request is pushed a second time after 15 minutes. If it expires with no answer, the chat is told that nothing ran. At most five cards wait at once: a new one retires the oldest that has waited over ten minutes.
- A choice HQ cannot make alone arrives as a **question card** (on the web and on the phone, in Needs you and in the chat where HQ asked): up to four questions, each with two to four options, HQ's own pick starred and already selected, one line under each option on what it does, and **Other** for your own words. **Send** answers it, **Not now** brings it back in four hours, and **Not answering** tells HQ no answer is coming so it carries on without one. Your typed words reach HQ exactly as you wrote them. A question that sets work going (starting the night, putting idle tasks away) also says so in your chat: when you answer, the app sends one plain sentence there as your own message, once, however many windows are open. If HQ decides it cannot do what you chose, the card tells you why instead.
- On the phone the same question also arrives as a **notice**. A low-risk question with one choice to make carries its two best answers as buttons, so you can answer from the lock screen or the watch without opening the app; any other question carries **Open**, and a single question also takes a typed reply (**Other**) right in the notice. The notice shows the question's words only when "Show HQ's reply text" is on. The Today widget on the HQ launcher lists open questions under the approvals, with the same two buttons only for a low-risk question and **Open HQ** otherwise. A risky question (anything that changes or sends something) never gets a one-tap button.
- **From a locked phone** (Settings, Notifications, "Answer from the lock screen", on by default, and only with a screen lock set). A plain tool approval that HQ itself calls low risk (R0 or R1), with nothing to read first, no outside text behind it and under 10 minutes old, shows its kind and risk with **Decline**, **Allow once** and **Open**, and needs no unlock. Anything bigger shows **Open** until you unlock: a high-risk ask (R2: it deletes or merges something, came after outside text, or HQ has no label for it) gets Decline and Allow once only once the phone is open, and a security change (R3: settings, tool servers, computers, HQ's own updates) is decided in the app, never from the notice. A helper's question never carries Allow on a locked phone, because its command is not on the notice. HQ checks every lock-screen answer again on its side and refuses an Allow it would not have offered, so an old notice or a changed app cannot allow more. Three or more asks that arrive while the phone is locked make one **N waiting** notice instead of one buzz each; when every one is low risk it carries **Allow low risk**, and when you unlock it goes. With the switch off, a locked phone shows only the kind of ask and every notice stays on its own. Notification details (the request's own words) are on by default and still show only while the phone is unlocked.
- A plain question ("should I restart the session?") has two or three tap answers and **Something else**. A question about access, a login, money, deleting something or production keeps its approval card instead.
- A helper's request can be allowed for the task, for the repository, or as a starter set (Node, Rust, mobile dev), so the next request of that kind does not ask. A command a helper's policy refuses can be allowed once for that session from one card that names the helper, the rule and the command. Your yes carries itself out: HQ restarts that helper with the line allowed and tells whoever asked, even if the helper had already stopped.

Everything allowed right now is listed with a Revoke button on the Access page. To take all of it back at once, use [Stop everything](UNDO_AND_STOP.md#stop-everything).

## Why HQ asks

Text from the web, an email or a document can try to talk HQ into doing something you did not ask for. Asking about each outside action keeps you the one who decides. After a chat has read outside text, HQ is stricter still: it narrows what a helper it starts may do, and turns HQ starts by itself (a helper's driver turn, a routine, a follow-up) cannot change HQ's own settings at all.

What counts as outside text is narrow. A note you wrote yourself, opened by name, is your own words and leaves the chat clean; a note an agent wrote, one you edited after an agent, an import or a note changed outside HQ still counts as outside text, and so do search results. A call that only asked for approval and did not run marks nothing.

## Quieting the questions you do not need

You can silence a topic, such as helpers or tips, or pause them all. Silenced items still arrive in the Inbox, with no push, no notification and no badge. A question about something HQ itself wants to do can never be silenced, so a new kind of approval is never hidden by accident.

To see how much HQ asks and from where, run `hq approvals census`; the morning brief carries the same load in one line. For what is planned to cut it, see [Walking away](WALK_AWAY.md).

For the exact list of calls and the rules behind them, see [Owner approval](security/OWNER_APPROVAL.md).
