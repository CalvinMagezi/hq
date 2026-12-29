# Work pass: an outside agent runs commands after one yes

An agent that calls HQ over `/mcp` (a claude.ai connection, an agent with its own key) can
write a change but could not check it on a real computer without starting a second agent to type
the commands. `work_pass` closes that: one card, then the agent builds and tests for a few hours.

It adds speed, not reach. The only callers that have the tool are full-scope ones, which can
already start a coding helper in a folder, and a helper runs commands.

## The card

The agent sends `request` with a computer, one folder, a number of hours (2 if left out, at most
8) and its reason. The card names the agent from what the gateway proved, the computer, the folder
as that computer resolves it, the hours and the agent's own words. One yes gives one pass, to the
caller and the request that asked: another caller cannot collect it, and neither can the same
connection without the id HQ handed back.

## What a command can do

Every command runs in the strict helper sandbox with the logins hidden, whatever
`agent_host.sandbox.profile` says. A computer that cannot build that sandbox runs nothing.

| Can | Cannot |
|-----|--------|
| Change files in the pass's folder and in build caches | Change anything else |
| Read what the strict profile lets a helper read (tool installs, shell and git config) | Read saved login files or HQ's own files |
| Reach package registries and the hosts on the agent allowlist | Reach any other host |
| Run up to three at a time, until the pass ends | Outlive the pass |

The folder must be inside the home folder, not hidden, not under `Library`, `bin` or
`Applications` (files there run by themselves), and not refused by `agent_host.spawn_cwd_deny`.

HQ does not look for dangerous words in commands. The sandbox is the wall, because the agent is
treated as one that may already have read a hostile page.

## What stays with the owner

The pass is for running commands. It gives nothing that merges, pushes with the owner's logins,
sends, pays, changes HQ, drives the owner's browser or reaches a phone. Those keep their own
cards, or stay in the owner's own chat.

## Ending it

- `end`, by the agent.
- The hours run out: the daemon closes any command still running, and the computer itself ends it
  at the same time, so a command there ends even when HQ cannot reach it. A host older than this
  has only the daemon.
- Stop everything. A command on a computer that does not answer is stopped when it does.
- A restart of HQ forgets every pass. A command already running is closed by the daemon when its
  pass would have ended.

Commands are background runs (`host_jobs`), so they show in the desktop app under "Started from HQ
chat". They post no line in the chat.

## What it leaves open

- What the agent writes in the folder is code the owner may later run outside the sandbox. The
  same is true of any helper.
- The allowlist the owner set for helpers applies here too. If it names a site that takes uploads,
  a command can send the folder's contents there.
- On macOS the strict profile lets a process reach the keychain files, as it does for a helper,
  and local ports listed in `agent_host.sandbox.loopback_ports`.
- A phone without a sandbox program (PRoot) runs no commands.

## Tests

`crates/hq-tools/src/work_pass/tests.rs`. One is ignored by default and runs a real command in the
real sandbox (see its comment).
