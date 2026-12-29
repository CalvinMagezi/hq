---
audience: build
order: 34
summary: "Build, run and test on an iPhone or iPad simulator or on Windows from chat, on GitHub's machines, with no computer of yours on."
updated: 2026-12-27
---

# Device runs (`device_run`)

HQ can try your app on an iPhone, an iPad or a Windows computer that you do not own or that is
switched off. The run happens on GitHub's machines: Mobile Safari on Apple's iOS Simulator, or Edge
on Windows. You get pass or fail, the errors the page raised and pictures.

Ask in the main chat, for example "open example.com on an iPhone and show me", or "run the tests of
`<owner>/<repo>` on Windows".

## What it is for, and what it is not

| Works | Does not |
|-------|----------|
| Open a web app, press, type, check words, take pictures | Let you touch the device yourself |
| Run a build or test command on Windows or macOS with Xcode | Test a real iPhone's camera, notifications or speed |
| Install a simulator build of an iOS app and picture it | Sign or send an app to the App Store |
| Work while every computer of yours is off | Keep anything: the machine is wiped after the run |

The simulator is Apple's, so layout and Safari behaviour are close to a real iPhone. It is not a
phone: check the last thing on real hardware.

## Set a repository up, once

Add `.github/workflows/device-run.yml`:

```yaml
name: Device run
on:
  push:
    branches: ["hq/device-run-**"]
permissions:
  contents: read
jobs:
  device:
    uses: <owner>/hq/.github/workflows/device-run.yml@main
```

`<owner>/hq` is the HQ repository you run, which must be public for another repository to call it.
HQ's code publishing may not write workflow files, on purpose. A pull request from you or from a
helper on a computer adds it, or HQ's `github` tool does after you approve its card.

## How a run goes

1. HQ calls `device_run` with `action: start`. **One card** shows the repository, where it will run,
   every command and every step. It asks every time, because a command runs with the repository's
   code and the internet. It tests the default branch, or a `ref` that names a branch or tag of
   that repository. A commit id or a pull request ref is refused, since either can be a stranger's
   code.
2. HQ pushes a branch `hq/device-run-<id>` holding one file, `.device-run.json`.
3. `action: result` waits for the run, saves the pictures under `_media/device-runs/<date>/<id>/`,
   shows HQ the first four and removes the branch.

A run takes about a minute on Windows and five to ten on an iPhone, more when GitHub has no free Mac.

## The request

| Key | Meaning |
|-----|---------|
| `on` | `iphone`, `ipad`, `windows`. Default iPhone and Windows. |
| `url` | An address to open. With no `steps` it is also pictured. |
| `run` | A build or test command, run first. `bash` unless `shell` is `pwsh`. |
| `serve` | A command that keeps serving your app while the steps run. |
| `steps` | What to do in the browser, below. |

Each step is an object with one of:

| Step | Does |
|------|------|
| `{"open": url}` | Goes there, retrying while a server starts |
| `{"see": words}` / `{"gone": words}` | Waits until the words are, or are no longer, on the page |
| `{"click": words}` or `{"click": {"css": "#save"}}` | Presses a button or link |
| `{"type": text, "into": label}` | Fills the field with that label or placeholder |
| `{"press": "Enter"}` | Also `Tab`, `Escape` |
| `{"wait": seconds}` | Waits, at most 60 |
| `{"shot": name}` | Pictures the page |
| `{"screen": name}` | Pictures the whole device, for a native app or the keyboard |
| `{"install": path, "launch": bundle_id}` | iPhone and iPad: installs a simulator `.app` your `run` built |

The first step that fails ends the run, with a picture of where it stopped.

## Without HQ

The workflow also runs from GitHub's Actions page: "Device run", give a public address, choose where.

## Privacy and cost

- **A public repository shows everything**: the request, the log and the pictures can be downloaded by
  anyone signed in to GitHub. Never put a password or a private address in a request.
- **A private repository pays for the minutes** from its GitHub plan. Linux is cheapest, Windows costs
  more and macOS costs about ten times Linux. Public repositories run free.
- The run gets no secrets of the repository and a read-only token.
