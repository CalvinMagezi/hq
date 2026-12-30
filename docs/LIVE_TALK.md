---
audience: owner
order: 18
summary: "Talk with HQ out loud on your Mac or your phone: how to start, what it can do in a talk, and what stays on your devices."
updated: 2026-12-30
---

# Talk with HQ

Speak to HQ on your Mac or your phone and it speaks back. It answers small things at once and passes real work to
the HQ you already use, which works on it while the two of you go on talking.

## The first time, on the Mac

1. Press **Option Shift Space**, or choose **Talk with HQ** in the AgentHQ menu.
2. The window lists what is missing:
   - **HQ's ears and voice**: one download of about 600 MB. It can be paused, and one that breaks
     off goes on where it stopped. A smaller set of about 200 MB mishears more.
   - **A quick model**: Gemma 4 in Ollama. `ollama pull gemma4:e4b` gets it. `gemma4:e2b` is
     smaller and quicker, and it works too.
   - **Your HQ**: it has to run, and the main window has to be signed in to it once.
3. Press **Start talking**. macOS asks once whether AgentHQ may use the microphone.

## In a talk

- **Just speak.** HQ waits until you have finished; a pause in the middle of a sentence is fine.
- **Cut in** whenever you like when you wear earbuds. On an open speaker HQ would hear itself, so it
  finishes first; **Stop speaking** makes it stop. The window lets you say which of the two it is.
- **Ask about your own things**: "What did I write about the water tank?" It looks in your notes,
  tasks and chat while you are still finishing the question, and answers from what it found. When an
  answer takes long it says one short thing ("One moment."), never twice in a row, and that is not
  saved with the talk.
- **Give it work**: "Compare the three solar quotes and write it up." HQ gets your own sentence, not
  the quick model's version of it, and does it as if you had typed it in the chat. The window shows
  what it is working on, and HQ tells you when it is done.
- **Take it back**: say "scratch that", "cancel that" or "stop that job" and HQ stops the last
  work you gave it in this talk, and says which. Said before it has answered you, it just drops what
  you said. Plain "stop" only quiets the voice.
- **Change it**: say what is different while HQ is on it ("make that Thursday"), and HQ gets your
  words for that work instead of starting a second job.
- **What stopping does not do**: it is the same as the Stop button. A request that already waits for
  your tap stays in HQ, so don't approve it there. Helpers already started are not stopped by voice.
- **Answer HQ's questions**: when HQ asks you something while you talk, it reads the question
  and its choices out in the next quiet moment. For what waited before, ask "what's waiting for me?"
  Answer in your own words ("the
  second one", "Thursday, please", "whatever you think is best") or tap a choice. HQ gets the words
  you said. Say "not now" and the question stays where it is.
- **Something needs your yes**: HQ says so, and its card shows in the talk. Turn it down by voice
  ("decline it") or with a tap. To allow it, tap **Review** on the phone or **Open in HQ** on the
  Mac and say yes there; on the phone the talk goes on meanwhile. A spoken yes never counts.
- **Plan something together**: say "let's plan the reading corner" or tap **Plan together**. See below.
- **Off the record**: nothing said while it is on is saved, and no work is passed on.
- **Type instead** when a name is hard to hear or the room is not quiet.
- Say "goodbye", press **End** or close the window to finish. A talk nobody speaks in for five
  minutes ends by itself.

Afterwards there is one card in your chat: how long you talked, what was decided, what HQ is doing
and what is still open. **Forget the words** removes the written talk from HQ and keeps the card.

## Planning together

Say "let's plan the reading corner", "help me think through the budget", or tap **Plan together**.
HQ then talks like somebody who works on it with you: it says what it thinks, names the weak spot and
asks one question at a time. It also waits longer when you pause, because you are thinking.

- **The plan is written while you talk**: what it is for, what you decided, the steps in order and what
  is still open. On the phone tap **Show the plan**; on the Mac it stands above the words.
- **It ends up as a note** in `Notebooks/Plans`, named after the plan and the day. If you change the
  note yourself, HQ leaves it as you made it and writes the rest of the talk to a new one.
- **"Build it", "write it up", "find out what it costs"** hand work to HQ, and the whole plan goes
  along. "First we measure the room" is a step of the plan, not work for HQ.
- **Ask "where are we?"** and HQ tells you from the plan.
- **Go on another day**: "let's carry on with the reading corner plan" brings it back, with what you
  changed in the note.
- **A choice or a step stays** until you say something about it, even when the quick model leaves it out.
- **Off the record** stops the note too. What is said then is not in the plan.
- Tap **Planning together** to go back to a usual talk. The plan stays in the talk.

The small model on your Mac makes a fair partner and sometimes misses the point of a plan. A
provider's model, over **Think online**, is better at it, and your words then go to that provider.

## On the phone

The phone hears and speaks by itself. It is too slow to also think at talking speed, so your Mac's
quick model does that, and HQ on the phone runs the talk.

1. On the Mac, open **Talk with HQ** and set **Talks on your phone** to **Think with this Mac**. It
   is off until you do, and AgentHQ has to be open there. The Mac must be paired with the phone.
2. On the phone, hold Home to open HQ and tap **Talk with HQ**.
3. The first time, it gets what is missing: the speech model of about 57 MB if dictation has not
   fetched it yet, HQ's voice of about 65 MB, and a small part that tells speech from noise.
4. Press **Start talking**.

A talk goes as it does on the Mac, with these differences:

- **The voice is another one.** Phonon, with two voices to pick from on the talk screen. It makes
  speech a tenth of a second at a time, so HQ begins to speak while the rest of the line is still
  being made. The phone measures how fast it is, and on a slow phone HQ begins a little later so that
  it does not stop in the middle. A phone that cannot keep up and still has the voice from before
  uses that, and the talk screen says so.
- **It ends when you leave the screen**, and is saved then. The microphone is never open behind
  another app or a locked screen.
- **Cutting in needs earbuds.** On the phone's speaker, tap **Stop speaking**. Android does not tell
  earbuds from a Bluetooth speaker, so HQ goes by the name and takes one it does not know for a speaker.
- **One talk at a time.** The Mac thinks for the phone or for its own window, not for both.
- **Without the Mac** there is no talk until you allow one, see below. Holding Home still answers in
  text.

### Without the Mac

On the talk screen, set **While no computer thinks along** to **Think online**. It is off until you
do, only that screen can change it, and it can be turned off there again. From then on, when no
computer lends its quick model (it is away, asleep, or in a talk already), one of the providers HQ's
chat is set up with answers in its place. With more than one, pick which: a small, quick model is
best here.

- A computer that lends always comes first. HQ waits about two and a half seconds for one.
- The screen says **Thinking online** and who gets your words for as long as such a talk goes on.
- What goes there: your words, today's and tomorrow's calendar, tasks that are due, the last lines of
  your chat, and what HQ looks up for you. **Never your sound.**
- Your folder rules (`egress.rules`) hold as in the chat, and every note that goes out is in the same
  record. Notes marked `audience: private` are not looked up. When a rule keeps any folder from that
  provider, it is not told the last lines of the chat, HQ's results or HQ's questions either,
  because they may repeat a note: HQ then only says that the answer is in the chat.
- A talk keeps the model it began with. When the Mac goes away in the middle of one, end it and start
  again.
- **Off the record** still means that HQ saves nothing. The words do go to the provider.
- With `local_only` on there is no such choice. In the config file it is `talk.cloud` and
  `talk.cloud_model`.

## What stays on your devices

On the phone:

- **Sound never leaves it**, and is kept nowhere.
- **Words go to HQ on the phone**, which asks your Mac's quick model over the paired, encrypted
  connection, or a provider if you allowed that and no computer lends one. The Mac gets what the front voice needs to answer (the last lines of the talk and what
  HQ looked up for it) and keeps none of it.

On the Mac:


- **Sound never leaves it.** A small program inside AgentHQ (`hq-voice`) hears and speaks. It opens
  no network connection, writes no file, and runs only during a talk.
- **The quick model runs on the Mac.** Only one that Ollama runs itself is used. One that Ollama
  passes on to somebody else's computer is never picked, whatever it is called.
- **Words go to your own HQ** and nowhere else: the lines of the talk, what to look up, and the work
  you asked for. Work is then done the way HQ does everything, with the models you chose for it.

## How quick it is

The window tells how long answers took lately, and so does the phone's talk screen, which also says
how much of the wait went to hearing you out, to the model and to the voice. On the Mac each part of the wait is kept as numbers, without any
words, in `~/.hq/desktop/talk/waits.json`: `turn` (noticing that you have finished), `words` (the
last of them), `think` (the model) and `voice` (the first sound), in milliseconds.

`~/.hq/desktop/talk/choices.json` holds what you chose. `model` names a model of your own, and
`timing` can change how patient HQ is:

```json
{ "model": "gemma4:e2b", "timing": { "pause_ms": 300, "give_up_ms": 1500 } }
```

`pause_ms` is the quiet after which HQ checks whether you have finished, and `give_up_ms` the quiet
after which it answers whatever the check says. While you plan together, `patient_pause_ms` (900)
and `patient_give_up_ms` (3000) take their place. Over **Think online** a talk asks the provider to
think little (effort `low`), whatever your chat is set to, so that answers come sooner. A model on
GitHub Copilot whose own list says it can answer without thinking first is asked to do that. The
connection to the provider is opened again as you begin to speak, without any of your words.

A question about your own things is looked up as soon as your words stand still for `ahead_ms` (250).
The model waits up to `ahead_wait_ms` (1200) for that, and after `meanwhile_ms` (4000) of silence HQ
says that it is still there. Only a question that names something of yours ("my notes", "our
meeting", "the project") is looked up this way. What is found goes to the model that answers, under
the same folder rules as everything HQ looks up.

Over a weak connection only words travel, never sound, so a talk needs very little of it. What hurts
is a request that hangs. After about twice the usual wait HQ asks again over a new connection and
takes whichever answers first, so on a bad line a question can count twice with your provider. An
answer that breaks off goes on from its last whole word. When nothing has got through for 5 seconds
and the provider cannot be reached, HQ says once that the connection is gone, keeps what you ask and
answers it when the connection is back, for as long as the talk is open. Hearing you, HQ's voice and
saving the talk need no connection.

## If something is wrong

| What you see | What to do |
|---|---|
| The microphone gives only silence | Allow AgentHQ in System Settings, Privacy and Security, Microphone, then start again |
| The first answer is slow, the rest are not | The model was not loaded yet. It stays loaded for 15 minutes after a talk |
| HQ answers itself | Choose **Speaker** under "Sound comes from" |
| HQ interrupts you | Raise `pause_ms`, see above |
| The phone is short of space | Settings, Speech model, **Delete HQ's voice** gives back about 65 MB. It comes back before the next talk |
| HQ says that the connection is gone | Leave the talk open. What you asked is kept and answered when the line is back |
| The phone says no computer is lending its quick model | On the Mac, turn on **Think with this Mac** and leave AgentHQ open, or allow **Think online** on the phone |
| This build came without HQ's voice | Update AgentHQ. An app you built yourself needs `scripts/desktop/build-voice.sh` |

## What a spoken word may settle

The microphone hears whoever is near, and a small model can mishear or be talked into things. So
words settle only what is safe to get wrong, and the server holds the rules
(`crates/hq-web/src/talk_api/cards.rs`), not the model or the window:

| What waits | By voice | By a tap in the talk |
|---|---|---|
| A question of HQ's from the chat, with one part and one choice, that HQ rates as easy to undo | Your saved line, matched to a choice, or passed on as you said it | A choice |
| Any other question (several parts or choices, more at stake, asked by a helper or another agent) | Only "decline" | Opens its card |
| A request for your yes, a connector to allow | Only "decline" | Opens its card |
| A sign-in, or anything typed as a secret | Nothing | Opens its card |

- The quick model can say that you answered. It cannot say what: that is read from your own line.
- An answer by voice counts only for the question that was read out last, and only for the next few
  things you say.
- What a question says is told to the quick model as information, and is left out of what goes along
  with later work.

## For whoever works on it

| Where | What |
|---|---|
| `crates/hq-talk` | The talk itself, with no sound and no network: turns, the front voice's rules, the session |
| `apps/voice` | `hq-voice`: microphone, speech to words, end of a turn, voice. Lines of JSON in and out |
| `crates/hq-desktop/src/talk` | Fetching the parts, Ollama, HQ's side over HTTP, and running one talk |
| `apps/desktop/src-tauri/src/talk_window.rs`, `apps/desktop/ui/src/talk` | The window |
| `crates/hq-talk/src/loan.rs`, `crates/hq-desktop/src/talk/lend.rs` | The Mac's quick model, lent for one talk through the bridge |
| `crates/hq-web/src/talk_api/live.rs` | `/api/talk/live`: a talk run by HQ for a phone that hears and speaks |
| `crates/hq-web/src/talk_api/cards.rs`, `crates/hq-talk/src/cards.rs` | What waits, and what may be answered in a talk |
| `crates/hq-web/src/talk_api/cloud.rs` | A provider's model in the place of a lent one, and what may be told to it |
| `crates/hq-talk/src/plan.rs`, `session_plan.rs`, `crates/hq-web/src/talk_api/plans.rs` | Planning: when it begins, its rules and notes, and the note in the vault |
| `apps/android/.../talk` | The phone's ears, voice, turns and screen |
| `crates/hq-phonon` | `hq speak`: makes the phone's voice, as a program of its own. Lines in, sound out |
| `crates/hq-web/src/talk_api.rs`, `ws/talk.rs` | `/api/talk`: the record, looking up, handing over, news and the card |

`cargo test -p hq-desktop --test live_talk -- --ignored` runs a whole talk from recordings; what it
needs is at the top of the file. `TalkLiveTest` in the Android app does the same for the phone. The safety rules are in `docs/security/DESKTOP.md`, "The talk
window".
