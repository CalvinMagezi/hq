---
audience: owner
order: 17
summary: "Give HQ the next job while it is still on the last one: the job card, its own chat, and the answer."
updated: 2026-12-27
---

# Work streams

A second job given while HQ is still replying runs beside the first one, instead of waiting for it
or changing what it is doing.

## What the owner sees

- While the main chat is replying, sending a message starts a new job. It gets a card under the
  message: working, needs you, done, stopped or failed.
- **Open** on the card shows that job's own chat: its steps, its approval cards, a Stop button and a
  box to add to it.
- When the job is over its answer arrives in the main chat as a new message that quotes what was
  asked.
- To correct the job the main chat is on, pick **Add to this one instead** above the box. To correct
  a job beside it, open that job and write there. When something in the chat is waiting for an
  approval, adding is the choice already made.
- Three jobs run beside the main chat at most. A fourth is not started: the phone keeps it and sends
  it when one ends, and the browser gives the words back.

There is no chat list and no switcher. The one long chat stays the place things are asked and
answered.

## Following what is running

**Work**, on the bottom bar and the web sidebar, lists what is running now: the jobs beside the chat
and the helpers at work, each with what it is doing and for how long. A job opens on its steps so
far, with its box to add to it. A job that waits for an answer says so and leads to the Inbox,
where it is answered. A finished job leaves the list: its answer is in the chat. Topics are one row
under the list, filed by HQ as before.

The list is `GET /api/work` (`hq-web/src/work_api.rs`). A helper is listed while it is working or
blocked and was seen in the last ten minutes (`hq_db::running_work`).

## How it works

- A stream is a chat of type `stream` with a row in `work_streams` (`hq_db::streams`): the main
  chat it came from, the message that started it, a title and a status.
- The app asks for one with `new_stream: true` on the `chat` frame. HQ honours it only when the main
  chat has a reply running and the message is neither off the record nor an edit. Otherwise, and
  from older apps and the chat relays, a message behaves as before: it steers the running reply or
  starts the next one.
- The stream's turns are sent the main chat up to that message, then the stream's own chat
  (`hq_agent::fold::streams`). The main chat is read each turn and never copied, so what it read
  from outside stays marked in the stream and what is scrubbed there is gone here too.
- The turn is an owner-typed turn: the same tools and the same approvals as the main chat. An
  "allow" given in one is good in the other.
- The main chat's history says which messages were taken aside, so a later turn there does not do
  the job again.
- The answer is posted into the main chat with the stream reply's taint, its files and its steps
  (`hq-web/src/ws/stream.rs`). A reply that only started helpers is not the answer: the stream stays
  open until the reply after them.
- Reminders, routines and tasks made in a stream belong to the main chat.
- Devices hear `stream_update` when a stream starts, waits and ends. Its answer is what notifies,
  not the reply inside the stream.

## Not yet

- HQ does not split one message holding several jobs, and does not move a long job aside by itself.
- Two streams that write in the same folder, or drive the same screen or browser, are not held
  apart. Coding helpers already are (`harness_session/checkout.rs`); HQ's own `host_run` is not.
- Telegram and Discord messages do not start streams.
