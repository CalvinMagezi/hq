# Publishing for a sandboxed helper

`harness_session_publish` lets a coding agent that cannot push ask HQ to push its branch and
open a pull request. This note says what HQ checks, what it never does and where the trust
sits. Usage and config: `docs/AGENT_SESSIONS.md`, "Publishing a helper's work".

## Who is asking

The caller is the session the gateway attested with the call's own session token
(`_hq_caller_session`). The tool reads no session, path or branch from the arguments; its
schema is a title and a body. The worktree and branch are the ones HQ recorded when it made the
worktree, and the host checks the branch is what the worktree has checked out. A call that did
not come from a launched session is refused.

## What the host checks

Everything below runs on the host, outside any sandbox, with the pinned git configuration of
`hq-host::host_git` (no hooks, no fsmonitor, no filter drivers, no `ext::` transport).

- The path is a worktree the host made (`worktrees/<repository>/<session>`).
- The branch name passes the same check as `github_write`, is the checked-out branch, and is
  not the default branch, `main`, `master`, `develop` or `release/*`.
- The tree is clean and the branch is ahead of `origin/<default>`.
- The diff from the merge base lists no file under `.github/`, `.circleci`, `.buildkite`,
  `.gitlab`, `.husky`, `.githooks`, no CI runner file (`Jenkinsfile`, `.gitlab-ci.yml`, and
  similar), no `.git*` file, no submodule pointer; it stays under the file count and per-file
  size caps; and no added blob, title or body is shaped like a credential or equals a secret in
  the host's environment. Blobs are read with `git cat-file`, so no filter or text conversion
  runs. The one exception is a workflow file the owner approved (below). Git reads the commits as
  they are: replace refs and grafts in the repository are ignored, so they cannot show these
  checks something other than what is pushed.
- A push needs a transport, so only `protocol.allow` is relaxed. The repository is refused if
  its own configuration sets a key that makes a push run a program (`host_git::PUSH_PROGRAM_KEYS`)
  or sends it elsewhere (`remote.<name>.pushurl`, `url.<base>.insteadOf`). The host's login is
  never offered to an address the agent chose.
- `origin` must be the repository the owner allowed. The tool learns it from a check-only call
  first, then publishes with that name and the host checks it again.

- Every commit it would send is read the same way, not only the final diff: the files of each, and
  its message, which a squash merge copies to the default branch.

## What does not go into a public repository

A push to a public repository cannot be taken back: GitHub keeps every commit it was given, a
deleted branch's too. HQ pushes with the repository's git hooks off, so it makes these checks
itself (`hq_core::private_words`, `hq-host` `publish/private.rs`). A private repository keeps its
own names, so there they say nothing. When GitHub cannot say which it is, it counts as public.

- **The owner's private words**: `~/.config/agent-hq/denylist` (or `$AGENT_HQ_DENYLIST`) on the
  computer that pushes, one regular expression per line, in any letter case. HQ adds what that
  computer gives away: the home folder when it carries a person's account name, and a Mac's name
  (`<name>s-MacBook-...`). Read in the title, description, branch, commit messages, file names and
  lines a commit adds. A line that was already in the file does not count, so a file that is
  public with the word in it can still be edited.
- **The wording of the owner's tasks**: `~/.config/agent-hq/task-words` (or `$AGENT_HQ_TASK_WORDS`),
  written by `scripts/task-words.py write` from a live HQ. Five words in a row from the title of a
  task about another project are refused, in the one repository the file names. Tasks about that
  repository are listed in `public-tasks` beside it. Limits: titles only, not descriptions; a title
  under five words or one that was fully reworded passes; CI has no copy of the list.
- **A real mailbox** as author or committer. The way out is GitHub's no-reply address. An owner who
  does publish theirs says so in their own git configuration, which HQ never reads from the
  repository: `git config --global hq.allowPublicEmail true`.

A refusal names the commit and the file, never the word. A list that is there and cannot be read as
patterns stops a public push instead of passing it. With no list, only the machine's own words and
the mailbox are checked.

The same checks hold `github_write` (words) and `git_pr` (words, mailbox and credentials, for its
texts and every commit it pushes). An unasked `host_run` push runs no hook either. Where the
repository installed this project's own hook (`scripts/git-hook.sh`, known by its content) HQ makes
the hook's check for words and mailboxes and asks the owner on a finding. A push to HQ's own public
repository is held to the private words with or without the hook; any other `pre-push` hook
still asks each time.

## One check for every way out

The destination test (`check_destination`: remote, repository, branch against a
`DestinationBinding`) and the content test (`check_content`: credential shapes, environment secrets,
host-blanked text) live in `hq_core::publish_check`, beside the branch and path rules above. The
helper publish and the unasked `host_run` push of an `hq/` branch share them; the second reads the
commits on the host first (`docs/security/OWNER_APPROVAL.md`, "The outbound check on an unasked
push"). New patterns go in `hq_core::redact`, not in a caller.

## The window that was closed

The unasked `host_run` push reads the repository's configuration (and every commit it would send)
in the same process and immediately before the push. Between that read and git starting, a process
already running in the work folder (an earlier approved background job, a watcher) could write a
`url.<base>.insteadOf`, `url.<base>.pushInsteadOf`, `credential.helper`, `http.*` or
`core.sshCommand` into `.git/config`. `-c` flags cannot undo an `insteadOf`, so the push no longer
runs in the work folder's configuration at all. It runs as `sh -c <fixed script> hq-push <sha> <url>
<branch>` (`outbound::push_script`): the script makes a scratch bare repository under `$TMPDIR`,
writes the work repository's object store (`git rev-parse --git-common-dir`, so a linked worktree
works) into its `objects/info/alternates`, and pushes `<sha>:refs/heads/<branch>` to the validated
address from there. Git reads the scratch repository's empty configuration and the owner's own
global one (so their credentials still work), never the work folder's. The checked words are
positional arguments, not spliced into the script, and the scratch directory is removed on every
exit (success, failure, signal). The remote-tracking update stays in the real repository
(`Checked::tracking_argvs`). A test pushes to local bare repositories with a redirecting
`insteadOf` and a hostile `credential.helper` in the work folder, from a plain and a linked
worktree.

What is left is narrow: the read of `rev-parse --git-common-dir` still happens in the work folder
(it only locates the object store), and a hostile process could still swap the objects directory
itself, which changes what is sent but not where. The limit stays the destination binding and the
owner's list of repositories (`agent_host.publish.repos`).

## What the content check cannot do

Content scanning finds credential shapes and the secrets in HQ's own environment, nothing else. It
cannot stop a secret that is encoded, split across lines, compressed, encrypted or written in words,
nor a document the owner would not want public. A pattern list is a net with holes, and a model
that has read hostile text can choose to get around it. **The destination binding is the real
limit**: it decides where something may go, and no scan changes that. In particular, a public
`origin` publishes to anyone: whatever is pushed there is readable by everyone and by every crawler
at once. For HQ's own public repository the check looks for private details too
(`hq_core::private_details`), which is the same kind of net. Keep unasked pushes to repositories where that is acceptable, and use
`agent_host.publish.repos` to list the ones HQ may publish to.

## What HQ never does

- Merge, approve, or enable auto-merge on its own say. A merge happens only through
  `harness_session_request_merge` and the owner's yes for one commit (below).
- Force-push, delete a ref, or push a tag. The refspec is `HEAD:refs/heads/<branch>` and a
  diverged remote branch is a failed push, not an overwrite. The one exception, which the owner
  allowed on 2026-12-17 and only HQ's own pipeline can ask for: a rebased `hq/*` branch HQ pushed
  itself replaces that push with `--force-with-lease=refs/heads/<branch>:<commit>` pinned to the
  exact commit HQ pushed, after every check above and a check that the new head contains the
  default branch's tip. If anyone pushed to the branch since, git refuses and nothing is
  overwritten. The request is the `_hq_native_publish_replace` argument, which the gateway and
  native sessions drop from anything a model or an MCP client sent.
- Touch the default or a protected branch, or publish hook or git control files.
- Publish a workflow file without the owner's yes for that commit (below).
- Fall back to another credential or API when `gh` is missing or logged out.

`gh pr create` runs from the HQ folder, not from the agent's repository, with `--repo`,
`--head` and the body on stdin, so repository configuration the agent wrote is not read by `gh`.

## The owner's say

By default the host's checks above are the gate, and a helper's pull request opens without a card.
With `agent_host.publish.ask_first: true`, a repository not listed in `agent_host.publish.repos`
needs the owner. The request is an inbox item with the same signed-approval path as a new project
folder (`harness_session/folder_request.rs`); nothing a helper or an MCP caller can reach signs an
approval. An approval lasts 30 days.

## Workflow files

A workflow runs with the repository's secrets as soon as it is pushed, so a branch that changes
`.github/workflows/*.yml` or `*.yaml` is pushed only after the owner taps a card, each time. The
owner allowed this on 2026-12-31.

- The host still refuses these files unless the hub says the push carries them, and then refuses
  a real push that does not name the commit the owner saw. Other CI files stay refused.
- The card shows the whole diff of each workflow file from the merge base. A change too large to
  show whole (more than 8 files or 12 KiB), a binary file or a link is refused, not summarised.
- The yes is signed, covers one repository, branch and commit, and is spent by the push. A new
  commit files a new card and withdraws the old one. It is never remembered for a repository, and
  the card is never approved in a batch.
- After the yes, HQ pushes by itself; the helper does not have to still be running.
- The computer's `gh` login needs the `workflow` scope:
  `gh auth refresh -h github.com -s workflow`.

## Limits of v1

There is no model review of the diff: the checks are mechanical, so a harmful change that is
not a credential and not a protected path is reviewed by the people reviewing the pull request.

## Merging a green pull request (`harness_session_request_merge`)

Off by default. `agent_host.publish.merge.enabled: true` turns it on; `merge.repos` lists the
repositories (empty means `publish.repos`) and `never_merge` lists repositories HQ refuses with
the reason "open pull requests and never merge" (a client repository whose rule that is). The
tool takes one argument, `pr` (an address or `<owner>/<repo>#<n>`). It never merges by itself.

1. HQ refuses a repository that is off the list or on `never_merge`, with no host call.
2. The host reads the pull request with its own `gh` (`pr.merge` without an approved commit) and
   refuses unless it is open, not a draft, from a branch of the repository itself, targeting the
   default branch, not from a protected branch, mergeable, free of merge commits, and every check
   reported passed (none pending, none failed; no checks at all is a refusal).
3. HQ files one inbox item naming the repository, title, number, head commit and the passing
   checks. The approval is signed, spent by exactly one merge, and bound by `args_digest` over
   `{repo, pr, head_sha}`, so a new commit is a different request and asks again. It lasts 24
   hours; a dismissal is a no for that commit only.
4. The helper gets `waiting_for_owner` and calls again after the owner answers. Only then does
   the host re-read the pull request, require the head to equal the approved commit and the
   checks to still be green, and run `gh pr merge --squash --delete-branch --match-head-commit
   <sha>`, once. GitHub itself refuses the merge if a commit landed in between.
5. HQ comments on the session's task and records a `merge` event.

Never: force, `--admin`, auto-merge, a repository outside the list, a fork, the default branch
as head. The helper's arguments carry no approval, commit or session; identity comes from the
gateway's attested session, and nothing a helper or an MCP caller can reach signs an approval.

## Merging from the owner's chat (`pr_merge`)

A helper's request above needs a setting that is off by default and a repository on a list. The
owner's own chat has a second way that needs neither, because the owner is the one asking:
`pr_merge`.

1. `action: check` with `prs: ["<owner>/<repo>#<n>", ...]` (or pull request addresses). HQ reads
   each one on a computer (the one that last ran a helper in a worktree of that repository, or the
   `host` named, or the default host) with the host's own `gh` login and the same rules as above,
   and reports what is ready and why the rest is not. Nothing merges and nobody is asked. The read
   is kept in memory for three hours.
2. `action: merge` with `prs: [{pr, sha}]`. The approval layer asks the owner once for the whole
   call. The card lists every pull request with its repository, number, title, branch, commit and
   the checks that passed. Those facts are the host's read from step 1 (`approval_note::stored_text`),
   not the model's words, and the approval is bound to them: a call for a pull request HQ has not
   read, or read at another commit, is refused before any card is made, and a fresh read after the
   yes asks again.
3. On the yes the governance layer sets the owner secret (`owner_attestation`), the one every
   change from chat needs. Only then does the tool merge, one pull request at a time, each with the
   approved commit. The host reads the pull request again, requires the head to still be that commit
   and the checks still green, and runs `gh pr merge --squash --delete-branch --match-head-commit`.
   A pull request that moved is skipped and reported, and the rest still merge.

The card is the allowance. `agent_host.publish.merge.enabled` and `merge.repos` are not consulted,
nothing is remembered for the next call, and the approval covers only the pull requests and
commits on the card. `never_merge` still wins: HQ refuses those repositories at the check.
A helper that asks for a merge while that setting is off is told to hand the job to the main chat
or to flip the setting, with the exact key names, instead of a bare refusal.

Never: force, `--admin`, auto-merge, a fork, a draft, a red or running check, a repository on
`never_merge`. A call from a helper, a driver turn, a watch or the MCP gateway carries no owner
secret, so `merge` refuses there. A chat that has read outside text still asks, with the same card.

## Merging on green, with no card (`agent_host.publish.merge.on_green`)

The one case where HQ merges without a card. Off by default (an empty list): every merge above
waits for the owner. The owner turns it on for a repository by listing it, with one approval card
from the chat (`config_edit`, whose card says in capitals that it allows merges with no card), or
in the config file. Removing the repository turns it off. A job card never covers a merge
(`docs/security/JOB_ENVELOPES.md`); this is a separate standing rule of the owner's.

It applies only when every one of these is true, decided in Rust by `hq_core::merge_on_green`
with facts from HQ's own records and the computer's read, never from a model's words or pull
request text:

- the repository is listed and not on `never_merge`;
- the pull request is one HQ's pipeline published: the watch HQ recorded for it names an `hq/*`
  branch and the computer reads that same branch now;
- the newest independent review of that pull request approved it (`review_runs`);
- CI went green on the commit the pull request is still at;
- the computer listed the changed files (an older host does not: the card is used) and none is a
  protected path: a CI folder (`.github`, `.circleci`, `.buildkite`, `.gitlab`) at any depth,
  `docs/security/`, `crates/hq-db/sql/` (migrations), `apps/android/`, `apps/desktop/`, `deploy/`,
  `scripts/ci/`, `SECURITY.md`, `deny.toml`, `rust-toolchain.toml`;
- fewer than `merge.on_green_per_day` (5, at most 20) merges on green were made in the last 24 hours.

If any of that fails, the card is raised as always, with one clause in the chat line saying why
(no file name from the pull request is quoted). If all hold, the host re-reads the pull request
with its own login and runs the same `gh pr merge --squash --delete-branch --match-head-commit`
as the card path, so a commit that landed in between stops it and the card is raised instead.
Each merge, and each refusal, is a row in the append-only `envelope_audit` under
`standing:merge-on-green`, and the owner gets one inbox item (no push) and one chat line. The
pipeline's merge step then completes the slice and starts the next one as it does after a tapped
card. Never: force, `--admin`, auto-merge, a fork, a draft, a red or running check.

