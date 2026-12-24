---
audience: owner
order: 15
summary: "One long chat, kept tidy: how HQ files your chat into topics, and how to fold, fix or undo them."
updated: 2026-12-24
---

# Topics

HQ has one main chat. There is no New chat and no list of old chats, on the phone, the web, the
desktop app, Telegram or Discord. Topics keep it readable: HQ files stretches of the chat under a
name, folds them behind a card, and brings them back when you return to them.

**Topics is a place of its own**, beside Vault and Chat: the third tab at the bottom of the phone and
of a narrow web page, and a link in the side rail on a wide one and in the desktop app. It lists

- **Needs you**: something in that topic waits for your answer,
- **New answers**: HQ answered in that topic's chat and you have not looked yet, on any device (the tab
  shows how many),
- **HQ is working on**: a reply or a helper is running there (the tab has a green dot while one is),
- **Recent**: the other open topics, newest first, with **New** on those made in the last day,
- **Settled**: the quiet ones, behind one tap.

Each row says where the topic stands, once HQ has written that. The search field looks at names, tags
and that line at once, and then at what was said: messages that hold your words come under **Said in a
topic**, and a tap opens the topic at that message.

Tap a topic to open it. It has a chat of its own, so a long piece of work runs beside the main chat
instead of queuing behind it: it opens with where it stands, the last things said, up to three ready
messages, and a box to carry on in. On the phone Back returns to the list as you left it, and the Chat tab is always the main chat.

**Ready messages** are what you may want to say next, such as "Compare the two hosting plans" or "Catch
me up on this". A tap sends exactly the words on the button. HQ writes them when it writes where the
topic stands, in the same model call, and fills in the rest from the topic's tasks with no model at all,
so opening a topic costs nothing. They show in an empty topic chat and after six quiet hours, never in
the middle of a conversation.

A request raised in a topic says so on its card, and so does the notice when HQ answers there while you
are not looking: a tap opens that topic.

Topics are on unless you turn them off. Your own answer in the app wins over the config file.

## What you see

- **A card where work happened.** Once a stretch of work goes quiet, it folds into a card in the chat
  with the topic's name, where it stands, when it happened and how many messages it holds. Tap it to
  read the whole topic beside the chat (on the phone, as its own page) and write inside it.
- **"5 topics".** Quiet neighbouring cards collapse into one row so a busy day stays short.
- **A day label** above the first message of each day.
- **A From chip** on a reply that drew on another topic, with Continue there.
- **Topics in the Vault.** A note or folder shows the topics it belongs to as chips. A topic has a page
  with its notes (and how each got there), the folders it follows, and a way back into the chat. Vault
  home shows your open topics in one row.

## HQ and your topics, from the main chat

HQ knows your topics: their names, where each stands, and which are working or waiting for you.

- **Ask it to pass work on** ("have the website topic fix the contact form"). It goes to that topic's own
  chat at once, and the reply carries a card, **Passed to Website**, that says how it goes there and opens
  it. When the work ends HQ posts one line in the main chat, with the same way in.
- **HQ offers it** when what you raise will take several steps and has a place of its own: **Carry on in
  Website?**, or **Start a topic: New laptop?** when there is none yet. The card shows the exact words that
  would be sent. **Send it there** makes the topic if it has to, starts the work and opens the chat. **Not
  now** takes the card away, and HQ does not offer the same topic again for a week.

HQ cannot do either once the main chat has read outside text (a web page, an email, a file from someone
else) or for a message sent off the record.

## Tidying while you are away

After you have been away for the fold time (an hour by default), HQ files the messages you have read
under your topics, makes a topic of its own for any new subject of six or more messages, and folds
them. When it is done it leaves one line, such as "Tidied 14 messages into 3 topics while you were
away", with Undo.

It never touches a message you have not seen, and it never deletes one. A daily cap on model calls
keeps a long backlog from running up a bill, so a big chat is read over a few nights. Switch it off
with **Tidy while I'm away** on the Topics card (ask HQ "what can I change?") or
`topics.classify: false`.

A topic with no new message for seven days **settles**: it goes back into the chat at its original
time, with a `#tag` header and no card. A topic you kept open, or one with something waiting on you, a
running helper or a task in progress, stays open. A new message or **Bring back** reopens it.

## Doing it by hand

- **Fold into a topic** (a message's menu): pick messages, name a topic or choose one, Fold.
- **Fix this topic** (long press a card, or the icon on a topic page): rename, merge, move messages
  out, keep open, remove.
- **HQ's offer** to fold a new subject shows above the message box with Fold and Not now.
- Ask in words: "fold the invoice messages into the Kitende topic" works too. HQ can fold, suggest,
  unfold, settle and bring back, but not after the chat has read outside text (a web page, an email).

Every change says what it did and has Undo. A reply that moved messages between topics also gets the
one Undo on that reply ([Undo and Stop everything](UNDO_AND_STOP.md)).

## Search

Type a topic's `#tag` in Search to see that topic first, then its notes. Words after the tag narrow
the notes. In the chat part of Search, matching topics come first, and a message filed in a topic
shows its tag.

HQ searches the same way when you ask it something: by a topic's name, by where it stands and by meaning,
so "what about the plumber?" finds a topic called Water tank repair. What it finds in old messages
says which topic each came from.

## What follows the topic you are in

When HQ is sure which topic you are writing about, it reads that topic's short note for the turn: where
it stands, its open tasks, reminders and notes, and where you left off if you have been away. That
guess runs on the device with no model call. A task, helper, routine or reminder you start from a topic
reports back into that topic, and a helper you start there is told what the topic is about (never your
messages).

## Settings

| Setting | Default | What it does |
|---|---|---|
| Topics switch (Topics card) | on | Topics at all. Off, the chat is exactly the chat it was |
| `topics.fold_after_minutes` | 60 | How long a stretch is quiet, or you are away, before it folds |
| `topics.classify` | on | Tidy while I'm away |
| `topics.settle_after_days` | 7 | When a quiet topic settles back into the chat |
| `topics.route` | `card` | `card` gives HQ the topic's note when it is sure; `shadow` only logs the guess; `off` |
| `topics.classify_calls_per_day`, `topics.summary_calls_per_day` | 12, 24 | Caps on the model calls tidying and summaries may make |

Builders: the wire contract the phone and web follow is [Topics: the client contract](TOPICS_CONTRACT.md).
