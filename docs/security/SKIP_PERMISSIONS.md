# Skip permissions

One switch in the chat header. While it is on, HQ runs what the work needs on every computer, phone and
connected app it can reach, and asks you nothing. It is modelled on Claude Code's
`--dangerously-skip-permissions`, with two short lists that still wait and a few things nothing opens.
Turn it off for sensitive work: HQ then behaves as `docs/WHAT_HQ_ASKS.md` says.

It takes the place of walk-away mode in the phone app, on the web and in the Mac app. An older phone app
still has the walk-away clock (`docs/techdebt/walk-away-until-the-phone-app-has-the-switch.md`).

## Turning it on and off

- **Chat header:** the shield. **Turn on** has no end. **Or only for a while** gives 1 hour, 3 hours or
  until 7 AM. While it is on the shield is amber and says "Skipping permissions".
- **What was already waiting:** turning it on also says yes to what HQ asked in the last hour, where the
  switch would let the same step run. Money, messages to others and the rest of the lists below stay in
  Needs you, and so does an older card.
- **Off** holds from the next step on. **Stop everything** turns it off too.
- **Server:** `GET/POST /api/skip-permissions` (`minutes` for a timer) and
  `POST /api/skip-permissions/off`, behind your web token.
- **Only you can turn it on.** No tool, helper, connector or relay can:
  `crates/hq-tools/tests/skip_permissions_stays_with_the_owner.rs` fails if any other code calls the
  writer.

## Whose work it covers

| Work | Covered |
|------|---------|
| Your own chat, typed or spoken | Yes |
| A turn HQ starts to go on with that work | Yes |
| Helpers your chat started, and helpers they started | Yes: folders, logins, commands, pull requests, merges. A helper started only to read stays that way, and one kept to a folder stays in it |
| Work HQ starts by itself, such as sorting incoming mail | No |
| A connector, another device's question, another person's agent | No |
| A session you made read-only | No |

## What still waits

HQ puts these in Needs you without stopping, goes on with the rest, and says so once at the end of its
reply. No card rings your phone while the switch is on.

| Step | When |
|------|------|
| Spending money | Always |
| A message, mail or post to somebody else in your name | Always |
| Deleting a calendar event, or a calendar | Always |
| Sending a key or a password out | Once the chat has read text from outside |
| Deleting something outside a project | Once the chat has read text from outside |
| Changing what HQ itself may do | Once the chat has read text from outside |

A connected app that runs its other tools through one is judged by the tool it runs. A draft with a send
time or a send switch counts as a message.

A calendar delete is known by the phone's tool, the Google method, a connected app's tool name, a saved
key sent with `DELETE` to a calendar address, or a command such as `gws calendar events delete`. A click on a
screen or on a website does not say what it removes.

A `git` command that only works on the computer (`grep`, `log`, `show`, `commit`) sends nothing, whatever
file it names, and an `.env.example` is not a file of secrets.

Text from outside is a web page, a mail, a shared file, or what a command fetched (`curl`, `gh`). What a
build, a phone or a line over SSH prints is not. Claude Code has no
such check; its own guide keeps that mode for isolated machines because of it.

The two lists are two constants in `crates/hq-tools/src/skip_rules.rs`: `ALWAYS_HELD` and
`HELD_AFTER_OUTSIDE_TEXT`. The gate, the helpers and the list in the app all read them.

## Screens

HQ clicking on a computer's screen (`docs/SCREEN_CONTROL.md`) is covered like a command, with one
limit that matters: a click is only a place on a picture, so HQ cannot tell a Send or Pay button from
any other. It holds what the step says of itself (`effect`: pay or send always, delete after outside
text) and what the typed words say, read as a command. **A click or a keystroke HQ does not mark runs.**
A look at a screen counts as text from outside, since a screen can show a web page or a mail. And
while HQ's hands are on a screen the server takes no yes, so it cannot press its own buttons.

## What nothing opens

- Wiping a whole disk, a home folder or the vault. HQ refuses and nobody is asked.
- HQ's own keys, sign-ins, database and program file on the computer it runs on, for its file tools and
  its shell. A command through `host_run` can reach them, as it can everything else there: keys are
  taken out of what it prints, and once the chat has read text from outside it waits for you.
- A folder you listed in `agent_host.spawn_cwd_deny`, a repository in the never-merge list, a spending
  limit on helpers, and publishing when you turned it off: your own settings, not questions.

## How it works

`crates/hq-agent/src/governance/skip_permissions.rs` reads the switch for every call and, when it is on,
takes the whole decision there. A tool that has rules of its own reads
`hq_tool_api::skip_permissions::on()`, which is true only inside a call the gate let through. While it is:

- `host_run` runs a command as written, with your logins and with no seal around it.
- `host_file` moves any file between a computer and the chat, over one that is there too. Once the chat has
  read text from outside, bringing in a login and replacing a file outside a project wait.
- `bash` on HQ's own computer may write anywhere, use your logins and reach what is plugged in. It
  stays in its sandbox only to keep HQ's own places shut.
- A repository list, a count of helpers or a word that looks like a secret stops nothing.

Helpers go through `harness_session/skip_cover.rs`.

Every covered call leaves one row in `skip_permissions_log`: the time, the tool, whether it ran, waited
or was refused. Never its arguments.

## What it is not

- **Not a wall.** The lists read a command's words. A script that pays or writes to somebody, started by
  a name that says nothing, runs. Leave the switch off for work where that matters.
- **Not a full way back.** HQ still keeps a restore point around a plain delete, move or reset in a
  project when it can (`host_undo`), and none around anything else.
- **Not the end of what it granted.** A login or a folder a helper was given while it was on lasts its
  usual time. Stop everything ends those as well.
