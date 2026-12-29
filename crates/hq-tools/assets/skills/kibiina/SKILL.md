---
name: kibiina
description: Keep an app's database, files or a website on several of the owner's own devices with Kibiina
hints: [kibiina, back up the database, keep a copy on my other devices, serve my website from my devices, host it on my own devices]
provenance:
  mintedBy: hq
---

# Kibiina

Kibiina keeps one encrypted history across a small group of the owner's devices (a "circle"), with no server to rent. It is its own program on a computer, run with `host_run`. It is experimental: it is never the only copy of anything.

## Which job is it

- **An app's database kept safe on a second device**: `db keep`. It is not a live second database.
- **A folder on several devices**: `keep <folder>` there, `fetch <folder>` on the other.
- **A static website served from the owner's devices**: the owner packs it, then `app install`, `app serve`.
- HQ's own vault and database are **not** this: use HQ's backup.

## First

1. `host_list`, pick the computer. `host_run` `["which", "kibiina"]` (no card). Missing: say so, and that the install line is in the README at github.com/CalvinMagezi/kibiina. Do not install it yourself.
2. `["kibiina", "doctor"]` then `["kibiina", "status"]`. Every `kibiina` call is a card: run few.

## What only the owner does

`setup`, `init`, `join` a new device, `restore`, `restore-test`, `new-words`, `app key`, `app pack` (it signs with the owner's key and passphrase), `link`. They print or ask for the eight recovery words, a passphrase or the private link line. HQ refuses to run most of them. Give the owner the exact command to type, and never ask them to paste the words back.

## Commands HQ runs

```
kibiina sync
kibiina db keep <name> --sqlite <file>        one copy; then kibiina sync
kibiina db list [<name>]                      "[not sent yet]" means only one device has it
kibiina db check <name>                       proves the newest copy can be rebuilt
kibiina db restore <name> <new file>          never writes over a file
kibiina app install <file>
kibiina app status | app rollback
```

`db take <name> <new file>` moves the database's home to this device, and `remove` takes a device out: ask the owner first.

## Long-running

`sync --every <seconds>`, `db keep ... --every <seconds>` and `app serve --app <name> [--public-host <name>]` run until stopped, so `host_run` would time them out. Start one in a terminal that stays open (`host_terminal`, which asks first), or give the owner the command.

## A website from the phone

The phone app has **Serve a website** (the owner types the name there; chat cannot change `edge_apps`). The name must point at their `hq edge` server.

## Say what happened

Report which device now holds the newest copy and whether it was sent. A command that ran is not proof of a second copy: `db list` and `status` are.
