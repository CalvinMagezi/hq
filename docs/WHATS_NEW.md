---
audience: owner
order: 26
summary: "The What's new list after an update: where it comes from, how a pull request words or hides its line, and where to see it again."
updated: 2026-12-09
---

# What's new

After an update installs, the first time you open HQ on the phone or in the desktop app, one short list says
what changed since the last build you saw. Close it with **Got it** and it does not come back for that build.
To read it again: **Settings, Install and version, See what's new** on the web and the desktop app, and
**Settings, Updates, See what's new** on the phone. There each recent build has its own heading.

It shows only builds newer than the last one you closed the list for, grouped under Phone, Desktop, Browser
engine and HQ, at most twenty lines, with a count of the rest. The first time a device runs this it records
the build and shows nothing, so a fresh install is not met by a month of changes. If HQ is rolled back to an
older build, the older build is recorded, so the next update shows again.

## Where the list comes from

Nobody writes it per release. The Release workflow runs `scripts/release/whats_new.py` after the web build and
writes `whats-new.json` into the web build, so the file is hashed, packaged and signed with every other web
file, and the phone, the desktop app and the browser read the same copy from their own HQ (`/whats-new.json`).
A build made by hand has no file, and the list is simply not there.

Each commit on main since the previous release tag (`v<x>.<y>.<z>-main.<N>`) becomes one line: its title with
the trailing `(#123)` taken off. The heading comes from the title's first word (`Desktop:`, `Phone:`,
`Android:`, `E2E:`), or else from the files it changed (the Android app, the desktop app, the e2e engine),
or else it is HQ. A change that only touches docs, tests, scripts or CI, or whose title starts with `CI:`,
`Docs:`, `Chore:`, `Test:`, `Refactor:`, `Revert:` and the like, is left out.

## Saying it better, or hiding it

Add one line anywhere in the pull request description (or in a commit message):

```
whats-new: Terminals open faster after an update
whats-new(phone): Search keeps its place when you go Back
whats-new: skip
```

The first replaces the title. The second also picks the heading (`phone`, `desktop`, `engine` or `hq`). The
third hides the change. Write it as the owner would say it: what is different for them, in plain words, one
line, no hype. A line is cut at 200 characters and is shown as plain text, never as markup.

## File shape

```json
{"schema": 1, "version": "0.9.1-main.1078", "build": 1078, "date": "2026-12-09",
 "releases": [{"build": 1078, "tag": "v0.9.1-main.1078", "date": "2026-12-09",
               "entries": [{"area": "desktop", "text": "...", "pr": 1146}]}]}
```

`build` is the build that served the file, and `releases` holds the last thirty published builds, newest
first, with the build being made as the first. The apps keep one number per device (the last `build` closed),
in the browser's own storage on the web and the desktop app, and in the phone's settings on Android.

## Which build you see

The web app and the desktop window show the list of the HQ they are talking to. When the desktop app opens
the phone's HQ, that is the phone's build, so the desktop list changes when the phone updates, not when the
desktop app does.
