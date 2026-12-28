# Contributing to Agent-HQ

Pull requests to this repository are limited to the maintainer, who sets the
project's direction. Bug reports and ideas are welcome as issues, and forking is
encouraged: HQ is MIT licensed, so you can build and run your own version. This
file covers setup and the checks every pull request must pass. By participating you agree to the
[Code of Conduct](CODE_OF_CONDUCT.md).

## Reporting bugs and security issues

- Bugs and feature requests: open a GitHub issue using the templates.
- Security problems: do not open an issue. Follow [`SECURITY.md`](SECURITY.md).

## Dev setup

Requirements: Rust 1.89 or newer (edition 2024), a C toolchain and OpenSSL
headers on Linux (`build-essential pkg-config libssl-dev`), and
[bun](https://bun.sh) for the web UI. Ollama, SearxNG and the host are optional; web search works without them (docs/WEB_SEARCH.md).

```bash
git clone https://github.com/CalvinMagezi/hq.git
cd hq
cargo build -p hq-cli                  # debug build of the hq binary
cargo run -p hq-cli -- install         # scaffold a vault and ~/.hq/config.yaml
cargo run -p hq-cli -- doctor          # verify setup
cd apps/hq-web && bun install && bun run build   # web UI
```

`CLAUDE.md` and `AGENTS.md` describe the layout, entry points and conventions in
more detail (they are also the instructions AI assistants read in this repo).
Copy `.env.example` for local environment variables. Never commit real keys,
tokens, chat ids, hostnames or personal data; use placeholders such as
`example.com`. That includes the maintainer's own name: `scripts/personal-data-scan.sh`
reads the copyright holder from `LICENSE` and fails on that name anywhere but the
copyright lines. Write "the owner" in docs and a made-up name such as Ana in tests.

## Git hooks

Run `./scripts/install-hooks.sh` once per clone, and again if you ran it before it
installed three hooks. From then on every commit:

- runs rustfmt over the staged `.rs` files and re-stages them, so the CI format
  check never fails on formatting alone (`HQ_SKIP_FMT=1 git commit ...` skips
  this for one commit);
- refuses staged changes, or a commit message, that look like secrets or personal data.

Every push reads each commit the remote does not have yet: its message, its author, its
file names and every line it added, a line a later commit took out again included. This
is a public repository and GitHub keeps every commit it was given, a force-pushed or
deleted one too, so the push is the last moment at which stopping helps.

- **Your address.** A commit has to carry a GitHub no-reply address (GitHub, Settings,
  Emails). If you do publish yours, say so once: `git config hq.allowPublicEmail true`.
- **Names only you know.** People, companies, private repositories and your own hosts go in
  `~/.config/agent-hq/denylist`, one extended regex per line. It never leaves your machine.
- **Your own HQ tasks.** Sample tasks, notes and messages are made up, never copied from a live
  HQ. List the task prefixes that are about this repository in `~/.config/agent-hq/public-tasks`,
  run `scripts/task-words.py write`, and five words in a row from any other task's title are
  refused. CI does not have that list, so your hooks are what stops it.
- **A made-up key in a test** carries `gitleaks:allow` in a comment on its line.
- **A photo** with a place, a camera or an owner's name in it is refused. Strip it first.
- To check something by hand: `bash scripts/personal-data-scan.sh --text FILE` (its first
  lines list the other modes).

A file that is only partly staged is not rewritten, since re-staging it would
pull your unstaged edits into the commit. The hook stops and asks you to run
`cargo fmt --all` instead.

## Checks before you open a PR

All of these must pass:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd apps/hq-web && bun run build        # when you touched the web UI
```

Notes:

- CI runs `cargo nextest run --workspace` plus `cargo test --workspace --doc`. Install nextest
  with `cargo install cargo-nextest --locked`; it runs every test even after a failure and
  `cargo nextest run -p <crate>` is the fast loop. Plain `cargo test --workspace` stops at the
  first failing test binary, so read the totals if you use it.
- Optional, local only: a shared compile cache such as `sccache` (`RUSTC_WRAPPER=sccache` in your
  shell profile) can speed up several worktrees. The repository does not require it or configure it.
- Tests that need external state (a real vault, Ollama, the network, an
  authenticated harness binary) must be `#[ignore]` with a reason and an opt-in
  command. They are diagnostics, not gates.
- If you touch shell scripts under `deploy/` or `scripts/`, run `shellcheck` and
  `bash -n` on them.

## What CI runs

The `CI` workflow (`.github/workflows/ci.yml`) runs on GitHub-hosted runners with a read-only token
and no secrets, so a fork can run it unchanged. The one check to require on `main` is **`CI gate`**:
it passes when every job it needs passed or was skipped because the change cannot touch it (a
docs-only change skips the Rust jobs; `scripts/ci/changed-areas.sh` decides, and runs everything
when unsure). To reproduce a job locally:

| Job | Run it with |
|-----|-------------|
| Rust (fmt, clippy, test) | the three commands under "Checks before you open a PR" |
| Rust (macOS check on Linux) | `ZIG_PYTHON=<venv>/bin/python bash scripts/ci/macos-cross-check.sh` (setup in the script's header) |
| Web | `cd apps/hq-web && bun install --frozen-lockfile && bun run build` |
| Supply chain | `cargo audit` and `cargo deny check` (`cargo install cargo-audit cargo-deny --locked`) |
| Secret scan | `gitleaks git . --config .gitleaks.toml --redact` |
| Personal-data scan | `bash scripts/personal-data-scan.sh` |
| Migration numbers | `sh scripts/check-migration-numbers.sh --base origin/main` |
| Workflows | `actionlint`, `zizmor --offline .github/workflows` and `python3 -I scripts/ci/workflow-policy.py` |
| Script tests | `bash scripts/ci/<name>-test.sh` (most scripts under `scripts/ci` have one) |

The workflow files follow rules that `scripts/ci/workflow-policy.py` checks: actions pinned to a
commit, a top-level `permissions:` that grants only read, a timeout on every job, hosted runners on
pull requests, secrets only behind an `environment:`, one Rust toolchain and versioned tools.

The maintainer's CI also scans each pull request against a private list of words that must not
appear (the `PERSONAL_DENYLIST` secret). Your copy has no such list: that status is green and says
only the baseline scan ran. If you add the secret and want a missing one to fail, set the
repository variable `PERSONAL_DENYLIST_REQUIRED` to `true`. Releases are signed by
`release.yml` with keys in the `release` environment; see `docs/RELEASING.md` and
`deploy/runner/RUNBOOK.md` before turning it on in a fork.

## Pull request expectations

- Branch from `main`, keep the change focused, and explain the why in the
  description. Link the issue if there is one.
- Add or update tests for behavior changes. Fix the root cause rather than the
  one call site a bug report names.
- Follow the surrounding code style. Named constants instead of magic numbers,
  error paths before happy paths, no new abstraction for a single call site.
- Update docs when behavior, config or CLI output changes, and add a changelog fragment: one file
  `changelog.d/<slug>.<kind>.md` (see `changelog.d/README.md`). Do not edit `CHANGELOG.md` itself; the
  fragments are folded into it when a release is cut.
- A shortcut you knowingly leave is a file `docs/techdebt/<slug>.md` (see `docs/techdebt/README.md`),
  not a new row in `TECHDEBT.md`, which is frozen.
- Security-relevant changes (auth, sandbox, governance, updater, anything that
  parses untrusted input) get extra scrutiny. Describe the threat you considered.
- Keep commits readable. Squash noise before review if asked.
- Maintainers: once checks you can run locally are green, open the PR and enable auto-merge
  (`gh pr merge --auto --squash`) rather than waiting on CI, and start the next task from current
  `main` in a separate worktree.

## A private copy of HQ

A GitHub fork of a public repository is always public. To keep your own changes private, make a
private copy instead; the MIT license allows it.

**From the template.** On the repository page choose **Use this template**, then **Create a new
repository**, and set it to **Private**. The copy starts from a single commit, without this
repository's history, and is not linked to it the way a fork is.

**With the full history.** Create an empty private repository (for example
`<your-owner>/hq-private`), then:

```bash
git clone --bare https://github.com/CalvinMagezi/hq.git
cd hq.git
git push --mirror https://github.com/<your-owner>/hq-private.git
cd .. && rm -rf hq.git
```

**Taking later updates** works the same for either copy:

```bash
git remote add upstream https://github.com/CalvinMagezi/hq.git
git fetch upstream
git merge upstream/main   # a template copy needs --allow-unrelated-histories the first time
```

Signed updates for a server run from your copy follow the "Your own fork" notes in the README.

## Optional integrations

HQ works without Discord, Telegram, Google Workspace, the host, Ollama or SearxNG
(`web_search` has a built-in keyless engine pool).
Code that depends on one must degrade cleanly when it is absent, and must never
make an instance-specific service a default.

## License

By contributing you agree that your contributions are licensed under the
[MIT License](LICENSE).
