---
audience: owner
order: 200
summary: "Count HQ as a contributor on GitHub, with its own avatar, on the repositories you list."
updated: 2026-12-17
---

# Crediting HQ as a GitHub contributor

HQ can add one `Co-authored-by` line to the work it publishes, so GitHub counts HQ as a
contributor, with its own avatar, on the repositories you list. It is off until you set it.

## How GitHub decides

- A commit counts for an account when its author line, or a `Co-authored-by` trailer, carries an
  email that belongs to that account. The public noreply form is
  `<id>+<login>@users.noreply.github.com`; a GitHub App's bot account is
  `<id>+<slug>[bot]@users.noreply.github.com`.
- Only commits on the default branch count, and merge commits do not. Today's contributors list
  for `calvinmagezi/hq` already shows this working: the `claude` account is counted from the
  trailers Claude's own sessions add.
- A squash merge writes one new commit. The trailer has to be in that commit's message, as the
  last paragraph. HQ's repositories squash with the default "commit messages" setting, so a
  trailer in the pull request description alone does not survive; HQ's own merge writes the
  message itself (below).

## What HQ adds, and where

Only for a repository listed under `contributor.repos`, never rewriting a commit that exists:

| Where | What |
|-------|------|
| `harness_session_publish` (a helper's pull request) | the trailer is the last paragraph of the pull request description |
| `harness_session_request_merge` and `pr_merge` (HQ's squash merge) | the message is the pull request title and description, with the trailer last. Without the setting HQ's merge command is unchanged |
| `github_write` (the `hq-edge` harness) | the trailer is the last paragraph of the commit message and of the description |

Commits a helper makes itself in its worktree are not touched. Merges HQ does not make (a person
pressing the button, `gh pr merge --auto`) only carry the trailer if the repository's squash
default is "Pull request title and description" (Settings, General, Pull Requests), because HQ
puts the trailer in the description. Claude's own attribution lines are left as they are.

Only the public noreply address you configure is ever sent. The value is checked three times:
the config refuses any other address, the tools build one fixed line from it, and the host
checks the line again before it goes into a merge message.

## One-time setup (yours; HQ cannot do these)

1. **Make the identity.** Either:
   - use the GitHub App HQ already made for you (`hq github status` names it): open
     `https://github.com/settings/apps/<slug>`, under "Display information" upload
     `docs/icon.png` as the logo, and save. Or make a new App the same way under a name of your
     choice; or
   - make a free machine account (GitHub allows one per person) named for HQ, upload the logo as
     its avatar, and note its login.
2. **Find its id** (public, no token needed):
   - App: `gh api 'users/<slug>[bot]' --jq .id`. A 404 means GitHub has no bot account for the
     app yet: install the app on one repository and ask again.
   - Account: `gh api users/<login> --jq .id`.
3. **Set the config** in `~/.hq/config.yaml`:

   ```yaml
   agent_host:
     publish:
       contributor:
         name: HQ
         email: "<id>+<slug>[bot]@users.noreply.github.com"   # or <id>+<login>@users.noreply.github.com
         repos: ["<owner>/<repo>"]                              # "*" for every repository
   ```

   `config_edit` cannot change this; it is yours alone. A name or address that does not fit the
   shape credits nothing, so check the first pull request.
4. Update the computer's host to this build, so its `gh pr merge` can take the trailer. An older
   host refuses a merge that carries one, and says so.

## Check it worked

After the next pull request HQ publishes and merges: `gh pr view <n> --json body` ends with the
`Co-authored-by` line, and `gh api repos/<owner>/<repo>/commits/<sha> --jq .commit.message` ends
with it on the squash commit. The avatar shows in the repository's Contributors panel within
about a day (GitHub caches the graph).
