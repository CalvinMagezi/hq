---
audience: owner
order: 17
summary: "Give HQ the next job while it is still on the last one: the job card, its own chat, and the answer."
updated: 2027-01-02
---

# Work streams

A second job given while HQ is still replying runs beside the first one, instead of waiting for it
or changing what it is doing. HQ can also split one ask into such jobs by itself.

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
- Three jobs can be replying beside the main chat at once. A fourth is not started: the phone keeps
  it and sends it when one ends, and the browser gives the words back. A job that is only waiting
  for its helpers, or for an answer, takes no place.

There is no chat list and no switcher. The one long chat stays the place things are asked and
answered.

## When HQ splits an ask itself

An ask with parts that each take several steps, and do not need each other's results, does not have
to be done one part after the other.

- HQ keeps one part and starts up to two others beside it, each with its own card under a short
  line in the chat ("Split off to run beside this"). The owner does nothing and is asked nothing
  new: a part has the same tools and the same approvals as the reply that split it.
- If the parts have to be put together (a plan from three findings, a note that needs both halves),
  HQ is called once more when they have all ended and writes the result in the main chat. A push
  says it is ready. Pressing Stop before then drops that last step.
- One of the three places is always left for a job the owner sends.

## When HQ puts helpers on something

A reply in the main chat that starts helpers hands them to a job of their own, so their updates do
not fill the chat.

- A line in the chat says "Moved to its own job", with the job's card under it. **Open** shows who
  is on it and everything they report.
- The main chat hears from the job when it needs an answer (it ends in choices to tap, or starts
  with "Needs you:"), and when it ends. Approval cards go to the Inbox as before.
- Answering in the main chat works: HQ can talk to the job's helpers from there without taking them
  out of the job. Once a job has ended, the chat takes a helper back when it is asked something new.
- More work on the same task, or on another step of the same goal, goes back to the job that has it.
- HQ's code does this after the reply. It does not depend on the model choosing to.
- Nothing moves while the main chat holds a job card or a charter, and a lone reviewer or monitor
  stays where it was started.
- Stop ends the reply that is running, not the job's helpers, so the job stays open.

The move is `hq-web/src/ws/worker.rs`. A running goal has a job the same way, made with its first
update (`hq-web/src/ws/goal_job.rs`, `docs/GOALS.md`). It stays open while the goal runs. The line
that says a job started sends no notification.

## Following what is running

**Work**, on the bottom bar and the web sidebar, lists what is running now: the jobs beside the chat
and the helpers at work, each with what it is doing and for how long. A job opens on its steps so
far, with its box to add to it. A job that waits for an answer says so and leads to the Inbox,
where it is answered. A finished job leaves the list: its answer is in the chat. Topics are one row
under the list, filed by HQ as before.

The list is `GET /api/work` (`hq-web/src/work_api.rs`). A helper on a computer is listed from its
start until it finishes, and reads "Idle" while it sits at its own prompt. One whose turn is over or
that reported done leaves the list, and so does one whose computer has not been heard from for ten
minutes. HQ's own helpers, the ones a reply asks for with `spawn_subagents`, are listed until they
settle or run past their time limit, as "HQ on this phone" (both in `hq_db::running_work`). The
phone draws one circle over the chat for each helper in this list, so the circles, the list and its
count always agree.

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
- While a job is open, what was started from it (a pull request watch, a command on a computer, a
  watcher) reports into it (`hq_db::topics::chat::report_thread`).
- Reminders, routines and tasks made in a stream belong to the main chat.
- Devices hear `stream_update` when a stream starts, waits and ends. Its answer is what notifies,
  not the reply inside the stream.

A split is the `split_work` tool (`hq_tools::split_work`, started by `hq-web/src/ws/split.rs`):

- Only an owner-typed turn in the main chat has it, never off the record, and a job it started
  cannot split again. On the phone it is found on demand, so it adds nothing to a plain request.
- The line the card hangs under is HQ's own message, marked `meta.stream.started`. The part's
  instructions are the first message in its own chat.
- What the splitting reply had read from outside is carried to every part and to the step that puts
  them together.
- `split_work` can be refused: when the places are taken, HQ is told to do the work itself.
- One screen or browser is used by one chat at a time (`hq_tools::hands`). A second one is told to
  do something else first. The hold ends with the reply, or after ten idle minutes.
- Files are not held. Writing the whole of a note or file that another chat changed while the
  reply worked is turned back once, so it is read again first. Adding to one is never turned back.
- Each part is a model call of its own with the chat's history, so a split costs more tokens than
  doing the work in turn. The tool's description keeps it for parts of several steps.

## Not yet

- HQ does not move a job that turns out to be long aside by itself.
- What a shell command writes (`host_run`, `bash`) is not seen, so two streams can still overwrite
  each other that way. Coding helpers are held apart already (`harness_session/checkout.rs`).
- Telegram and Discord messages do not start streams.
