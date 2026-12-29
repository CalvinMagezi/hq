---
audience: owner
order: 34
summary: "Send text from one of your devices to another and copy it there."
updated: 2026-12-28
---

# Send to devices

Text from one of your devices, or from an agent working for you, to another device you hold. It waits
in HQ until you press Copy there. HQ never writes a clipboard by itself.

## Sending

| From | How |
|---|---|
| A browser, the Mac app or the phone app | Settings, **Send to devices** (or `/send`): type or paste, then Send |
| A terminal on a paired computer | `hq send "text"`, `command \| hq send`, or `hq send` alone for what is on that computer's clipboard. Add `--secret` for a password or a key |
| An agent | the `send_to_devices` tool. It returns no text and no id, and it cannot read the list |

## Taking it

Open Send on the other device. An Inbox line and a phone notice say that text is waiting and who sent
it, never what it says. A password or a key is covered until you press Show, and the phone app marks
it sensitive on the clipboard so Android and keyboards keep it out of their history. A browser cannot
do that, so a clipboard history on a computer may keep it.

## Limits

| What | Limit |
|---|---|
| Size | 16 KiB, text only. No control characters, terminal codes or text-direction marks |
| Kept for | 24 hours, or 10 minutes for a password or a key |
| Waiting | 10 from one sender, 40 in all |

## Where it is kept

In the Lockbox folder, under `sent/`, sealed with the machine's key like every Lockbox item. It is not
a Lockbox item: it is meant to come back out, to the owner's screen only. It is not in the vault, the
database or a backup. **Stop everything** and shutting the Lockbox delete whatever is waiting.

Only `/api/sent` returns the text, and only to the owner's own sign-in: an agent's API key is refused.
While HQ is clicking or typing on a screen it returns none of it.
`crates/hq-web/tests/lockbox_stays_with_the_owner.rs` fails if anything else starts reading it.

Everything goes through the HQ your devices are paired with, over the same connection as the rest of
HQ. When that phone is off or out of reach, nothing can be sent or taken.

## What this does not protect against

The device that copies it: any app that can read its clipboard can read it. An agent allowed to look at
that screen sees what the page shows. An agent can send you a
text that is not what it says, for example a command to paste into a terminal. Read it before you
paste it, which is why the sender is named and a text with several lines says so.
