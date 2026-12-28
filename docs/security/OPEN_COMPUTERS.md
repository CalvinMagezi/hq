# Opening a computer to HQ

Some computers are there to be worked on: a spare machine, or a phone left at home with a Linux on it. Saying yes to
every command there does not protect much and stops the work while you are away. You can open such a computer to HQ.

## Turning it on and off

Ask your own chat to open the computer, by its host name (`agent_host.open_hosts`). It shows one card that says what
stops asking. Off by default. To close it, ask to remove it from the list, or press **Stop everything**, which empties
it. HQ's own computer or phone can never be on the list.

## What runs with no card

Only for calls from your own chat that name an opened computer:

- commands (`host_run`), typing into a terminal there, moving files, fixes;
- steps on its screen, or on a phone it drives;
- starting a coding helper there with no sandbox.

For helpers your chat started there (and the helpers those start), permission dialogs that their command policy would
have left to you are answered yes.

## What still asks

| From your chat | From a helper on it |
|---|---|
| paying | paying |
| writing to other people | writing to other people |
| deleting outside a project | deleting, unless its policy already allows that delete |
| sending a key or a login file off the computer | a line that names a place logins are kept |
| reading or changing HQ's own files there | |
| tapping or typing on a phone with `adb shell input` | the same |
| starting a helper, once the chat has read a stranger's page or mail | |

Wiping a disk or a home folder is never opened. A helper's policy keeps what it refuses, and a question a helper has for
you is still yours.

## What does not change

- Turns HQ starts by itself, helpers of a claude.ai connection and outside agents keep the usual cards.
- A merge or a pull request by a helper is decided as before.
- The Lockbox: a helper still gets one card per item before it first uses it, and can never change or send anything.

## What this is not

HQ judges a command by its words. A script written to a file first hides what it does, so a web page or mail that fools
HQ, or fools a helper, could run something on an opened computer. On a phone's own Linux that also drives the phone
(see "A phone that runs its own host" in [SCREEN_CONTROL.md](../SCREEN_CONTROL.md)), that reach is the whole phone. Open
a computer only when you accept that.

Code: `crates/hq-tools/src/open_computers.rs`, `crates/hq-agent/src/governance/open_cover.rs`, and
`opened_dialog` in `crates/hq-tools/src/harness_session/skip_cover.rs`.
