---
audience: owner
order: 18
summary: "Talk with HQ out loud on your Mac or your phone: how to start, what it can do in a talk, and what stays on your devices."
updated: 2026-12-27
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
  tasks and chat, and answers from what it found.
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
- **Something needs your yes**: HQ says so, and it waits for your tap in HQ as always. A spoken yes
  never counts.
- **Off the record**: nothing said while it is on is saved, and no work is passed on.
- **Type instead** when a name is hard to hear or the room is not quiet.
- Say "goodbye", press **End** or close the window to finish. A talk nobody speaks in for five
  minutes ends by itself.

Afterwards there is one card in your chat: how long you talked, what was decided, what HQ is doing
and what is still open. **Forget the words** removes the written talk from HQ and keeps the card.

## On the phone

The phone hears and speaks by itself. It is too slow to also think at talking speed, so your Mac's
quick model does that, and HQ on the phone runs the talk.

1. On the Mac, open **Talk with HQ** and set **Talks on your phone** to **Think with this Mac**. It
   is off until you do, and AgentHQ has to be open there. The Mac must be paired with the phone.
2. On the phone, hold Home to open HQ and tap **Talk with HQ**.
3. The first time, it gets what is missing: the speech model of about 57 MB if dictation has not
   fetched it yet, HQ's voice of about 129 MB, and a small part that tells speech from noise.
4. Press **Start talking**.

A talk goes as it does on the Mac, with these differences:

- **It ends when you leave the screen**, and is saved then. The microphone is never open behind
  another app or a locked screen.
- **Cutting in needs earbuds.** On the phone's speaker, tap **Stop speaking**. Android does not tell
  earbuds from a Bluetooth speaker, so HQ goes by the name and takes one it does not know for a speaker.
- **One talk at a time.** The Mac thinks for the phone or for its own window, not for both.
- **Without the Mac there is no talk** for now. The screen says so at once. Holding Home still
  answers in text.

## What stays on your devices

On the phone:

- **Sound never leaves it**, and is kept nowhere.
- **Words go to HQ on the phone**, which asks your Mac's quick model over the paired, encrypted
  connection. The Mac gets what the front voice needs to answer (the last lines of the talk and what
  HQ looked up for it) and keeps none of it.

On the Mac:


- **Sound never leaves it.** A small program inside AgentHQ (`hq-voice`) hears and speaks. It opens
  no network connection, writes no file, and runs only during a talk.
- **The quick model runs on the Mac.** Only one that Ollama runs itself is used. One that Ollama
  passes on to somebody else's computer is never picked, whatever it is called.
- **Words go to your own HQ** and nowhere else: the lines of the talk, what to look up, and the work
  you asked for. Work is then done the way HQ does everything, with the models you chose for it.

## How quick it is

The window tells how long answers took lately, and so does the phone's talk screen, from the totals
of its last 200 answers. On the Mac each part of the wait is kept as numbers, without any
words, in `~/.hq/desktop/talk/waits.json`: `turn` (noticing that you have finished), `words` (the
last of them), `think` (the model) and `voice` (the first sound), in milliseconds.

`~/.hq/desktop/talk/choices.json` holds what you chose. `model` names a model of your own, and
`timing` can change how patient HQ is:

```json
{ "model": "gemma4:e2b", "timing": { "pause_ms": 300, "give_up_ms": 1500 } }
```

`pause_ms` is the quiet after which HQ checks whether you have finished, and `give_up_ms` the quiet
after which it answers whatever the check says.

## If something is wrong

| What you see | What to do |
|---|---|
| The microphone gives only silence | Allow AgentHQ in System Settings, Privacy and Security, Microphone, then start again |
| The first answer is slow, the rest are not | The model was not loaded yet. It stays loaded for 15 minutes after a talk |
| HQ answers itself | Choose **Speaker** under "Sound comes from" |
| HQ interrupts you | Raise `pause_ms`, see above |
| The phone is short of space | Settings, Speech model, **Delete HQ's voice** gives back about 140 MB. It comes back before the next talk |
| The phone says no computer is lending its quick model | On the Mac, turn on **Think with this Mac** and leave AgentHQ open |
| This build came without HQ's voice | Update AgentHQ. An app you built yourself needs `scripts/desktop/build-voice.sh` |

## For whoever works on it

| Where | What |
|---|---|
| `crates/hq-talk` | The talk itself, with no sound and no network: turns, the front voice's rules, the session |
| `apps/voice` | `hq-voice`: microphone, speech to words, end of a turn, voice. Lines of JSON in and out |
| `crates/hq-desktop/src/talk` | Fetching the parts, Ollama, HQ's side over HTTP, and running one talk |
| `apps/desktop/src-tauri/src/talk_window.rs`, `apps/desktop/ui/src/talk` | The window |
| `crates/hq-talk/src/loan.rs`, `crates/hq-desktop/src/talk/lend.rs` | The Mac's quick model, lent for one talk through the bridge |
| `crates/hq-web/src/talk_api/live.rs` | `/api/talk/live`: a talk run by HQ for a phone that hears and speaks |
| `apps/android/.../talk` | The phone's ears, voice, turns and screen |
| `crates/hq-web/src/talk_api.rs`, `ws/talk.rs` | `/api/talk`: the record, looking up, handing over, news and the card |

`cargo test -p hq-desktop --test live_talk -- --ignored` runs a whole talk from recordings; what it
needs is at the top of the file. `TalkLiveTest` in the Android app does the same for the phone. The safety rules are in `docs/security/DESKTOP.md`, "The talk
window".
