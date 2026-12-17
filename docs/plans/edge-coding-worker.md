# Edge coding worker

> **Retired.** The `hq_coder` tool, the `edge-task` queue and its daemon task were removed in slice 5 of the edge harness work. Coding on GitHub from HQ is now `harness_session_spawn` with `harness: "hq-edge"` (`crates/hq-tools/src/harness_session/edge/`). Kept as a record of the design.


HQ's own agent loop doing small coding tasks on a phone, with no laptop and no third-party coding
agent. The phone fetches a repository, a sub-agent edits it with HQ's file tools, and the result
goes back to GitHub as a branch and a pull request. CI on that pull request is the test runner:
a phone has no toolchains, and the worker never needs one.

## Why not a coding agent under PRoot

Running Claude Code or similar on Android means an Ubuntu userspace under PRoot. That is about
700 MB of bundles, a ptrace slowdown on every system call, an app pinned to `targetSdk 28`, and
redistribution questions for the agent binary. HQ already ships a Rust agent loop with file,
search and edit tools in `libhq.so`, so the worker costs no new binary. The model runs remotely
(an Anthropic API backend in `backends:`), so the phone's CPU barely matters.

## Steps

| Step | What | Where |
|------|------|-------|
| S0 | A sub-agent on the phone runs on an API backend declared in `backends:` | config only |
| S1 | `github_clone` without git or gh: the default branch's tarball, unpacked as untrusted input, with a base record beside the checkout | `crates/hq-tools/src/github/tarball.rs` |
| S6 | `grep` without ripgrep | `crates/hq-agent/src/coding/search_fallback.rs` |
| S2 | `github_write`: the checkout's changes as an `hq/` branch and a pull request | `crates/hq-tools/src/github/write.rs`, `changes.rs` |
| S3 | A worker preset (file and search tools, `github_clone`, `github_write`, no shell) and a first live run against a small repository with fast CI | preset done (`WORKER_TOOLS` in `crates/hq-agent/src/builder.rs`; the worker's own turn has no file tools either, and its coding child gets file tools and no shell). Live run on a phone: `mobile-helpers.md` |

## `github_write`: what it may do

Since HQ Coder (`docs/plans/mobile-helpers.md`), a connected GitHub App comes first: its token covers
the one repository, its installation is the allowlist, and `github_write.repos` only narrows it. A
child sub-agent can now be confined with `allowed_paths`.

- **Off by default.** Without an App, it refuses every call until the owner lists repositories in
  `github_write.repos`. `config_manage` refuses that key. Agents cannot write the config file
  either, because the governance layer denies the active config path to every file tool.
- **Its own token.** It reads only `HQ_GITHUB_WRITE_TOKEN`, never the read-only `GH_TOKEN` or
  `GITHUB_TOKEN`, and sends it only to `api.github.com`. Use a fine-grained token limited to the
  listed repositories: Contents and Pull requests read and write, Actions read, no Workflows. On
  the phone, store it under Settings, Keys on this phone.
- **Branches under `hq/` and pull requests only.** No other branch, no force, no merge, no
  deleted ref, redirects not followed. A branch that already exists must sit at a commit this
  tool made there, so a person's later push to that branch is never rewritten. A push identical
  to the branch adds no commit. Branch protection on the default branch is a cheap server-side
  backstop.
- **Nothing that does not parse is pushed.** Before it publishes, `github_write` parses every changed
  file of a supported language (Dart, TypeScript and JavaScript, Rust, Python, Kotlin, JSON, YAML,
  TOML; `crates/hq-syntax`, tree-sitter) and refuses the push when one has an ERROR or MISSING
  node. The reply lists `file:line:column`, the message and the line. Deleted files and other
  extensions pass; a YAML file with `{{` (a template) is not checked. The `hq-edge` machine hands
  the report to the coder and publishes again, at most twice (`max_syntax_fixes`), then blocks the
  session with the report. A tree-sitter grammar can reject valid code (known: Kotlin's one-line
  `interface X { fun f(): T }`), see `docs/techdebt/syntax-gate-grammar-false-positives.md`.
- **Records the worker cannot touch.** The base commit and the commits pushed per branch live in
  `<hq dir>/github/<owner>/<repo>/` (`base.json`, `pushed.json`), which `governance::secrets`
    denies to every file tool. A worker can therefore neither point a push at another commit nor
  claim someone else's branch as its own. The denial binds file tools and the shell's path
  classifier; a session with a shell can still reach the folder through an obfuscated path,
  which is one more reason the worker preset has no shell.
- **Only the checkout is read.** The checkout must resolve inside the clone folder, which is
  created readable by its owner only. Each file is opened with `O_NOFOLLOW | O_NONBLOCK`, so a
  pipe swapped in cannot hang the call. The open handle is checked for one name and a plain file,
  and the kernel's own path for it (`/proc/self/fd`, `F_GETPATH`) must be inside the checkout. Links, hard links, special files and `.git` entries refuse the
  push, so a link to a secret outside the checkout cannot be published. Caps: 100 changed files,
    5 MiB per changed file, 25 MiB per push. A checkout missing more than 20 files, and more than a
  tenth of the fetched commit, is taken for a cleared cache and fetched again rather than pushed
  as deletions.
- **No workflow files.** A changed path under `.github/` refuses the push. A pull request from an
  `hq/` branch in the same repository runs CI with the repository's Actions secrets before anyone
  reviews it, so a repository a worker pushes to should hold no Actions secrets, or gate them
  behind an environment that needs approval.

## The scope guard before a push

Before `hq-edge` pushes, the machine reads what the checkout changed against the base commit
(`github/preview.rs`, the same `changes` walk `github_write` pushes from): the files added,
modified and deleted, and the lines added and removed in each. No model is involved.

A session declares the paths it may edit with `owns` or a `Scope:`, `Owns:`, `Target scope:` or
`Target directories:` line in its prompt or task. `owns` wins over such lines, only path-shaped
words of a line count, and a declaration naming no usable path refuses the start. A path matches a folder and everything under
it. With no scope, or with every changed file inside it, the push goes out at once.

When a changed file is outside the scope, the session holds the push and raises a scope-drift
decision on itself. The owner's phone gets no card: HQ's driving turn is woken
(`edge_scope_drift`), reads it with `harness_session_pending` and answers with
`harness_session_answer`:

- option 1 approves. The push goes out, and the pull request body and the completion summary list
  the out-of-scope files.
- option 2, or `decline` with a message, returns the coder to editing (or fixing CI) with the
  message as steering. Nothing is pushed. The third decline of one push blocks the session.

With nobody to decide (no chat watches the session, Drive is off, or the chat's daily driver turns
are used up) the session blocks at once. An unanswered decision blocks it after
`Limits::scope_max_polls` looks (about 24 hours). Either way nothing is pushed. A diff that cannot
be read also blocks a session that declared a scope. The `ready_for_review` event and `harness_session_status` carry the compact
diff: files, `+`/`-` lines and the files HQ approved outside the scope.

## Why taint does not gate it

A worker reads repository text, issues and CI logs, all untrusted, so its session is always
tainted (`governance/taint.rs` marks `github_clone` and `github_read`). A taint gate would make
the tool useless. The risk taint guards against here is exfiltration: an injected instruction
that gets a secret published. That is handled at the boundary instead:

- every changed file, its path, and the branch name, commit message, pull request title and body
    are scanned for credential shapes (`hq_core::redact::credential_spans`) and compared verbatim
  with the write token and every secret-named variable in HQ's environment, and a match refuses
  the whole push (the refusal names the file, never the value). The base record keeps hashes of
  the shapes each file already held when fetched, so a test fixture or an `.env.example` may be
  edited, but any shape it did not hold, and any live secret, is refused;
- a tainted session cannot read secret files in the first place (`governance/secrets.rs`);
- everything lands in a pull request that a person reviews before it reaches the default branch.

The scan is a heuristic over known shapes, not a boundary. It misses short or unusual secrets,
encoded text (UTF-16, base64) and private but non-secret text such as a vault note copied into
the checkout, and a pull request body can carry text out through a rendered image link. The real
limit on what a worker can publish is what it can read: the worker preset (S3) must confine the
worker's `allowed_paths` to its checkout and scratch folder. S2's safety argument depends on
that, and S3 has to deliver it.

A file swapped for a link between the walk and the read is caught by `O_NOFOLLOW` and the parent
check; a folder swapped mid-read needs a second process racing the tool, which a worker without a
shell does not have.

## Phone notes

- `TMPDIR` is the app's cache folder (`HubService`), so checkouts live under
  `cacheDir/hq-github-clones`. Android may clear the cache under storage pressure, so the worker
  must tolerate a vanished checkout by fetching again.
- With a `backends:` chain configured, provider keys saved in Settings reach a model only through
  a backend entry that declares them.

## Working tasks without being asked

`github_write.dispatch_tasks` is on by default, and is armed only by a connected App or a listed
repository. The daemon task `edge-worker-dispatch` (every two
minutes, in the Full and Mobile editions; Lite does not run it. A phone's data saver, on by
default, leaves it running: an idle tick is a database query, and `dispatch_tasks` is already
the owner's choice to spend on queued work) picks up open tasks tagged `edge-task` by itself, so a task filed from the phone, the web app
or a chat becomes a pull request with no other machine involved.

- **Which task.** The most urgent open one that nothing blocks, that is unassigned or assigned
  only to `hq`, and whose title or description names a repository in `github_write.repos` as a
  whole word or as a GitHub URL (`o/r` is not found in `o/r2`). The tag is the worker's own, so a task that is only
  about the worker (tagged `edge-worker`, say) is never taken for work. The task can also name
  its worker models, in the order to escalate through.
- **One at a time.** Nothing new starts while the worker's reply is still running, or while an
  `edge-task` task is in progress under a live lease.
- **How.** It asks HQ, through the same path as `hq_ask`, to load the `edge-coding-worker` skill
  and work the task. The skill is named in the question because a one-line question carries
  none of its hints. `github_write.dispatch_model` (owner-only, like the rest of the section)
  names the backend that drives it, for example `anthropic-haiku`; unset, the chat's chain does. The reply runs in a
  chat thread the owner can open and follow. The ask's key names the task and its last change,
  so the same version of a task is never asked about twice, and a task that changes (rework, an
  edit) is asked about afresh.
- **Nothing holds the queue.** A task whose reply ended without taking it (a provider error, a
  restart), or that the worker left in progress with no reply and no live lease, is moved to `blocked`
  with the reason as a comment, the tag `edge-task-parked` and a note in the owner's inbox, and
  the next task is taken. The worker skips a parked task, whatever its status, until the owner
  removes that tag. A
  queue task someone else moved to in progress (the owner working it by hand) is left alone,
  and the queue waits for it.
- **Off unless switched on.** The switch is under `github_write`, which `config_manage`
  refuses, and it does nothing unless the `edge-coding-worker` built-in is active in the running
  process.

The worker runs a full HQ turn on the task's text, so who can queue work matters. The handoff
and tasks keys and claude.ai connector grants cannot add the `edge-task` tag (directly or
through a promoted note's tags) or edit the title or description of a task that has it
(`refuse_queue_write`); they cannot change a queued task's tags either, so none of them can
unpark one. The owner in the app, the owner's own MCP clients and HQ's chat can. Comments
stay open to every key, so the worker's ask is marked `untrusted`: its turn starts under the
stricter policy for untrusted content (no secret reads, no network from bash) before it reads
the task. What the worker can push is still bounded by the owner's allowlist, and every result is a pull request a person merges.
