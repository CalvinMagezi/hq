---
audience: owner
order: 34
summary: "Let HQ's own coder build and test on your computers, with nothing to install or sign in there."
updated: 2026-12-30
---

# HQ's coder on your computers

HQ can do coding work on any computer it is connected to, with nothing extra installed or signed
in there. No Claude Code, no Copilot, no provider key. The computer runs HQ's own coder and the
model is still the one HQ uses, asked by HQ.

## Using it

Ask HQ to use its own coder on a computer and say where the repository is there. The tool call is
`harness_session_spawn` with `harness: "hq-edge"`, plus:

- `computer`: the computer, as HQ names it in its list of hosts.
- `folder`: the absolute path of a clone of the repository on that computer.

Everything else is the usual `hq-edge` session: HQ edits its own copy, pushes the `hq/` branch,
waits for CI, fixes what failed and leaves a pull request for you to review. The difference is
that the editing happens on the computer, where the coder can run commands, so it can build and
test before anything is pushed.

The computer needs:

- A running `hq host` from a release that has this.
- A sandbox program. macOS has one. On Linux, install `bubblewrap`. Without one the coder
  refuses to start. Windows needs WSL2.
- A clone of the repository, and whatever that project needs to build (its toolchain).

## How it works

1. HQ calls `coder.open` over the connection it already opens to the computer. The host makes a
   separate worktree at the commit HQ is working from and starts `hq code-worker` inside the
   sandbox. Your checkout is not touched.
2. When the coder needs the model it writes the request as a line. HQ reads it, asks its own
   provider and sends the answer back the same way.
3. When the coder is done it sends back the files that changed. HQ applies them to its own copy,
   and the worktree on the computer is removed.

Nothing on the computer connects to HQ, and no key or token is sent to it. A computer can only
get an answer to a request from a job HQ itself started.

## What the computer can and cannot do

The model chooses commands and they run **without an approval card**. They run behind the same
wall as the builds and tests HQ already runs unasked:

- They cannot read HQ's files or your saved logins (SSH keys, `gh`, cloud credentials).
- They **can** use the internet, and they can read and change other files in your home folder on
  that computer.

Text in a repository or a CI log can steer a model, so use this with repositories you trust.
Lockdown on the computer stops every coder job.

HQ treats what the computer sends as untrusted. It picks the model itself, drops attachments that
would make it read its own files, and applies only changes to ordinary files inside its copy,
never to `.git` or `.github`, and never through a link.

## What it costs

The model calls count against the same plan or credit as HQ's chat. Fixed limits stop a run at
100 model calls or 3 million tokens, and all runs on other computers together at 8 million tokens
a day (UTC).

A changed file that is not text, or is larger than 1 MiB, is not brought back. The report names it.
