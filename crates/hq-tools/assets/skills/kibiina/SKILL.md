---
name: kibiina
description: Keep an app's database, files or a website on several of the owner's own devices with Kibiina
hints: [kibiina, back up the database, keep a copy on my other devices, serve my website from my devices, publish a page on my own devices]
provenance:
  mintedBy: hq
---

# Kibiina

Kibiina keeps one encrypted history across a small group of the owner's devices (a "circle"), with no server to rent. It is its own program on a computer, run with `host_run`. It is experimental: it is never the only copy of anything.

## Which job is it

- **An app's database kept safe on a second device**: `db keep`. It is not a live second database.
- **A folder on several devices**: `keep <folder>` there, `fetch <folder>` on the other.
- **A static website served from the owner's devices**: the owner packs it, then `app install`, `app serve`.
- **HQ's own backup on other devices**: not by hand. See below.

## First

1. `host_list`, pick the computer. `host_run` `["which", "kibiina"]` (no card). Missing: say so, and that the install line is in the README at github.com/CalvinMagezi/kibiina. Do not install it yourself.
2. `["kibiina", "doctor"]` then `["kibiina", "status"]`. Every `kibiina` call through `host_run` is a card: run few.

## The circle and its computers

Use `kibiina_circle`, not `host_run`. `look` (no card) says which computers have Kibiina and are in the circle. `create` starts a circle: the eight words go only to the owner's screen, never to you. `add` lets another computer in with one card; HQ carries the codes itself, and none of them reaches you. A member reads everything in the circle, so ask the owner before adding a computer somebody else uses. Kibiina itself has no published release yet, so a computer without it needs a build from source.

The keeper (`kibiina hub`, on a computer that stays on) is still set up by the owner by hand. Without one, a new member gets the keys and nothing is copied to it. Joining a circle starts nothing that keeps running.

## Is it backed up?

Being in a circle is not being backed up. `look` gives each computer in one a `copy` part. Tell the owner `copy.summary` and claim no more than it says.

| Field | Values |
|---|---|
| `places[]` | empty: nothing is copied anywhere. `unknown`: that Kibiina cannot say, update it |
| `places[].copying` | `up_to_date`, `behind`, `not_yet`, `unreachable`, `unknown` |
| `places[].verified` | `yes` (read back, nothing added since), `out_of_date`, `failed`, `never` |
| `restore_tested` | when the eight words last rebuilt the circle on that computer, `never` or `unknown` |

`["kibiina", "check-copy", "--yes"]` reads each place back (a card; from a keeper it downloads what it checks). `restore-test` asks for the words, so only the owner runs it.

## What only the owner does

`setup`, `restore`, `restore-test`, `new-words`, `app key`, `app pack` (it signs with the owner's key and passphrase), `link`. They print or ask for the eight recovery words, a passphrase or the private link line. HQ refuses to run most of them. Give the owner the exact command to type, and never ask them to paste the words back.

## Commands HQ runs

```
kibiina sync
kibiina check-copy --yes                      can each place rebuild what this computer keeps
kibiina db keep <name> --sqlite <file>        one copy; then kibiina sync
kibiina db list [<name>]                      "[not sent yet]" means only one device has it
kibiina db check <name>                       proves the newest copy can be rebuilt
kibiina db restore <name> <new file>          never writes over a file
kibiina app install <file>
kibiina app status | app rollback
```

`db take <name> <new file>` moves the database's home to this device, and `remove` takes a device out: ask the owner first.

## HQ's own backup

The computer that copies HQ's backup from the phone can also put it in the circle. The owner adds `--circle` to their command, for example `hq backup pull --schedule --circle --into <folder> --key-file <file>`. It sends one copy a week (`--circle-every-days` to change it). The computer needs Kibiina and a circle. Restore on another device: `kibiina sync`, `kibiina fetch <folder>`, then `hq restore <folder>/hq-backup/hq-latest.hqbak --into <new folder>` with HQ's backup words.

## A page HQ made, for others to open

For the owner's own eyes, send the file with `file_deliver`. A link others can open publishes it: do this only when asked.

1. Put the page in a folder on the computer as `index.html`. Everything in the folder becomes public, so nothing private goes in it.
2. The owner makes a signing key once: `kibiina app key new <key file>`.
3. For each change the owner packs it with a higher number: `kibiina app pack <folder> --app <name> --version <n> --key <key file> --out <name>.kibapp`.
4. `kibiina app install <name>.kibapp --pin "<fingerprint>"` (`--pin` the first time only).
5. `kibiina app serve --app <name> --public-host <host name>`, left running behind their `hq edge`.

## Long-running

`sync --every <seconds>`, `db keep ... --every <seconds>` and `app serve --app <name> [--public-host <name>]` run until stopped, so `host_run` would time them out. Start one in a terminal that stays open (`host_terminal`, which asks first), or give the owner the command.

## A website from the phone

The phone app has **Serve a website** (the owner types the name there; chat cannot change `edge_apps`). The name must point at their `hq edge` server.

## Say what happened

Report which device now holds the newest copy and whether it was sent. A command that ran is not proof of a second copy: `look`, `check-copy` and `db list` are.
