# Approval dead ends: the map

The rule (the owner, 2026-12-20): HQ never hits a dead end. Whenever HQ needs permission there is a way
to ask on the phone, and once the owner says yes the action runs. The approval card is the last mile.
Nothing is allowed to end in "do it on GitHub", "edit the config file" or "ask me again from your
chat" when the owner is away from the laptop.

This file is the map of every place found where HQ refuses, blocks or sends the owner elsewhere, and
where each stands. It builds on `docs/security/OWNER_APPROVAL.md` and the earlier rounds (#1041,
#1050, #1054, #1062). It was made on 2026-12-20 by reading the code in three sweeps (GitHub and
publish, computers and self-change tools, governance and the approval transport). The rows marked
"checked" were re-read by hand and are covered by a test in this change; the others are the sweeps'
findings with their file references, not re-run.

Route key: **A** a card exists and approving it makes the action run. **B** a refusal with no card.
**C** the words send the owner to another place (config file, GitHub, "ask again"). **D** cannot
reasonably be approved from a phone (physical, external, or the owner's own deliberate rule).

## Fixed in this change (checked)

| # | Where | What was wrong | Now |
|---|---|---|---|
| 1 | `owner_resume.rs`, `ws/mod.rs`, `builder/tools.rs`, `hq-tool-catalogue` | **Approved, then nothing ran.** A call that waited more than 60 s was parked; the owner's later yes started a resume turn that did not list `config_edit`, `my_tool`, `host_update`, `remote_mcp_*`, `model_switch`, `desktop_mod`, `phone_adb`, `e2e`, `browser`, `routine` and the rest of `hq_core::self_management`. The prompt said "make the call again" and the model could not. | The resume turn lists exactly the tools of the calls the owner approved (`resume_allows`). Every call still goes through the gate with its signed approval, so only the approved arguments run. |
| 2 | `governance/park_raiser.rs`, `governed_tool.rs` | **Unattended turns could not ask.** A watch, routine, driver or follow-up turn that needed the owner got "ask you again from their chat". | In a web chat the call goes on a card with no model turn and is parked; the owner's yes resumes the chat (fix 1 makes the call runnable). At most 3 cards per turn, one per exact call. Relay chats keep the old refusal (see open row 1). |
| 3 | `pr_merge.rs` | **Merge approval went stale.** What `check` read was kept 3 hours in memory and its read time was part of the approved text, so a late tap, a restart, or a second `check` asked again. | Kept 24 h (the approval's life); a second check of the same commit keeps the first read time. A restart still forgets the read (the model checks again; the host re-reads the PR at merge time anyway). |
| 4 | `notifications_api.rs`, `desk_cap_api.rs` | **The phone could not answer** the desk spending-cap card or the paused-helper card (only the web app knew `raise_cap`, `stop_desk`, `resume_helper`). | Both list `approve` and `reject` too, mapped to Raise/Resume and Stop. The phone's ordinary approval card answers them. |
| 5 | `governed_tool.rs` | **Chats in another mode could not approve.** In a chat pinned to workspace-write or bypass, HQ's own settings tools (`config_edit`, `model_switch`, `pr_merge`, `routine`...) made no card and then refused "only after the owner approves it in chat". | Those tools ask in every mode where someone can be asked. |
| 6 | `approval_note.rs` | A `write_file`, `edit_file` or `file_edit_batch` over about 3,000 characters outside an allowed folder was "too large to approve. Split it". | One card carries about six pages (12,000 characters). |
| 7 | `host_run.rs` | A command with a secret-shaped word was refused without saying how to get a secret to the computer. | The refusal names `secret_request`, which asks the owner on the phone. |
| 8 | `harness_session/spawn_limits.rs`, `tools/spawn.rs` | **"Allow one more start?" was approved, then nothing started.** The model had to call `harness_session_spawn` again. | In a web chat the start itself is parked with its card (`spawn-limit-ok:<kind>`), so the owner's yes resumes the chat and the start runs. Outside a web chat the old wording stays. |
| 9 | `config_edit.rs`, `github/write.rs`, `harness_session/edge/*`, `merge.rs` | **"Add the repository to `github_write.repos` / `agent_host.publish.repos` in the config"** sent the owner to a file. | Both lists are `config_edit` keys: a card lists the new value with a loosening warning (security decision, see below). The refusals say "ask HQ and approve the card". |
| 10 | `hq_core::merge_check`, `hq-host/merge.rs`, `pr_merge.rs` | **A pull request with no checks, a failed or running check, or a merge commit was refused**, and nothing could override it. | The owner can accept exactly those on the card: `waive: [no_checks, running_checks, failed_checks, merge_commit]` per pull request. See the next section. |
| 11 | `pr_merge.rs` | `origin/main` did not compile (merge-on-green #1474 and any-branch #1476 both added `MergeAsk` fields). | Fixed in the same change, so the checks on this branch are meaningful. |

## Never a card for a call that cannot run (2026-12-24)

Found when the owner approved a `bash` command on the phone and the shell then refused: a phone has no
sandbox, so that command could never have run there. The rule since: what the owner approves either
runs, runs another way or on another computer, or is never offered.

| # | Where | What was wrong | Now |
|---|---|---|---|
| 12 | `coding/bash.rs`, `builder/tools.rs`, `agents/service.rs` | `bash` was offered on a device where a sandbox is required and there is none, so every approved command was refused, with words about a config file. | It is not offered there, to a chat or a helper HQ runs itself, and the prompt does not name it. A call to it anyway answers with the ways that work (`host_run`, `web_fetch`, the file tools). No setting is loosened. |
| 13 | `HqTool::cannot_run_now`, `governance/ready.rs`, `oauth/guard.rs` | The computer was off, locked down, too old or had no phone plugged in; or the program (`gws`) or the sign-in (`github_write`) was missing. The card came first and the refusal after the yes. | The tool is asked just before the card, in the owner's chat, in a turn with nobody there and for a connected agent. If the call cannot run, there is no card and the model is told why and what else works. |
| 14 | the same | **The yes was used up when the computer went off after the tap.** | The question comes before the approval is looked up, so the yes stays (for its 24 hours) and the same call runs once the computer is back. A computer that drops off in the second between the question and the run can still use one up. |
| 15 | `governance/batch.rs`, `session/run_steps.rs` | One card for several steps could list a step that could not run. | `run_steps` looks at every step first and says which one is stuck, and the card for calls made together stops before it. |

A new tool that asks the owner and needs a computer, a program or a sign-in answers
`cannot_run_now`; for a computer that is one line over `hq_tools::host_ready`.

The security decision in row 9: `github_write.repos` and `agent_host.publish.repos` widen what HQ
may push and open pull requests against, which the guard test used to keep off the phone. They are
now settable on a card because the alternative was a dead end with a config file at the end of it,
and the card names the repository and says it widens what HQ may write. Every other `github_write*`
key, the token, and `publish.merge.*` stay off `config_edit`. The test
`the_config_holds_nothing_that_widens...` exempts exactly `github_write.repos`.

## Merge refusals

All come from `hq_core::merge_check::judge_waiving`, run by the host on every read and merge.
`host_run` refuses `gh pr merge` and sends the model to `pr_merge`, so a refusal here must have a route.

| Rule | Now |
|---|---|
| Base is not the default branch (the client case, base `staging`) | **Done** (#1476): the card names both branches. |
| Head is a long-lived branch (`main`, `develop`, `release/*`, `staging`...) | **Done** (#1476): merged with a merge commit, branch kept. |
| No checks reported, a check failed, a check is still running, a merge commit in the branch | **Done here**: the owner can accept it. `check` says `owner_can_accept: <word>`; the model asks the owner, calls `check` again and then `merge` with `waive: [<word>]` on that pull request. The card prints "You are approving an exception: ..." with fixed words and the host's detail (check names). The host sets aside only the rules the read found broken and the call names; a different check that goes red later still stops it. GitHub's own branch protection still applies. |
| Draft | Left, **C**: `gh pr ready` is a second change on the pull request. Alternative: a helper marks it ready, then one merge card. |
| Fork head | Left, **D**: the head branch is not HQ's to delete or trust. |
| Conflict | Legitimate: a helper can rebase it. |
| Repo is in `never_merge` | **D**: the owner's own rule. Keep. |
| No computer connected, or `gh` not signed in there | **D** for now. M to L: merge with HQ's GitHub App token behind the same card. Meanwhile say exactly what waits ("PR 78 at <sha>, Mac offline"). |

The waiver is bound into the approval: the card text (fixed words per rule, built from what the host
read, not from the model) is part of the signed digest, and `merge` is refused as a `Refusal` when the
read found a rule broken that the call did not name, so the owner is never asked about an exception the
call did not spell out and never merges one they did not see. A host built before this change rejects
the unknown field and the model is told to update the host (`host_update`, one card).

## Still open, with the smallest fix

| # | Where | What happens | Route | Fix and size |
|---|---|---|---|---|
| 1 | `parked.rs`, `native_run.rs` | Telegram, Discord and `web:new` chats never park, so an approval resumes nothing; the model asks the owner to type "go". A card older than 10 minutes is retired at the 5-card cap and a late tap says "cleared". | friction | **Deliberately not built** (L). The owner works in the one main chat, which parks and resumes; a typed "go" in a relay chat still works. Revisit only if relay chats become a working surface. |
| 3 | `budget_gate.rs`, `settings_cards/spending.rs` | A hard LLM budget stops calls ("raising a limit is done on the Spending page"); an unpriced model needs `allow_unpriced_models` in config. The 100% alert is an FYI. | B/C | M: make the alert an approvable "raise one step for this period" and "allow this model". Not built: no spend budget is set today, so the hard stop cannot fire, and the Spending page is the same chat's settings card. |
| 4 | `session/loop.rs` (`session_cap_usd`, `background_run_usd`) | A background run stops at its cap: "[incomplete: stopped at the session budget cap]". | B | M: raise a parked "continue with $X more?" card. Not built: typing "continue" in the chat starts the next run. |
| 5 | `fleet_s1.rs`, `pr_watch/wake.rs`, `edge/machine.rs` | After the automatic fix rounds or CI re-runs, HQ "stops and tells the owner", with no way to grant more. | B | M: a parked "N more rounds" card. |
| 7 | `hq-host/lockdown.rs` | A lockdown (also tripped by a start-rate breaker) stops `host_run`, `e2e`, `browser`, `my_tool` runs until `hq host unlock` is typed on that machine. | B/D | L: an owner-only "Unlock" card whose answer is signed by an owner key, never an agent key. |
| 8 | `brain_guard.rs`, `isolation.rs` | Naming a helper on HQ's own brain subscription, or a harness that cannot be isolated after outside text, is refused with no card. | B | M: one-start card, same shape as the spawn-limit card. |
| 9 | `tainted_calls.rs` (30 fetches), `my_tool` propose after outside text | Flat refusals even when the owner could be asked. | B/C | S to M: route through `ask_instead_note`. |
| 10 | the rest of the "edit config" refusals ("turn on `publish.enabled`", `publish.merge.*`, `agent_host.unsandboxed.enabled`, `spawn_cwd_deny`, `governance.bash.sandbox`, `self_update.enabled`, "declare a Copilot backend") | The words send the owner to a config file, which a phone cannot edit. `config_edit` has no key for them on purpose: each switches off a safety layer. (`github_write.repos` and `publish.repos` are done, fixed row 9.) | C | Each needs its own decision from the owner: a per-call "allow this folder / start" card (the pattern of `publish.rs` `pending(repo)`), not a standing switch. |
| 11 | `config_edit.rs` (`remote_mcp_add`) | A server that needs a key cannot be added from the phone (no key goes through chat). | C | M: a `secret_request` target that writes `api_key` into that entry. |
| 12 | `github/write.rs`, `github/app.rs` (`NeedsConfirmation`) | "may expose secrets, confirm it in Connect GitHub first": the phone route exists but no card points to it. | C | S to M: an inbox item whose Approve calls `confirm_repository`. |
| 13 | `publish_check.rs`, `hq-host/publish.rs` | A helper's PR that touches `.github/workflows`, hook files or exceeds size limits is parked with no card. A typed-chat `git push` does ask. | B | M to L: `allow_paths` on the publish ask, bound to repo, branch, sha and the file list. |
| 14 | Android `approve_folder` | The folder-allow button exists on web only (one-shot approval works on the phone). | partial | S to M Android. |
| 15 | `owner_approval.rs` (`APPROVAL_TTL_HOURS`), `quiet_hold.rs` | A card unanswered for 24 h lapses; quiet hours hold pushes (only reminders and urgent R2/R3 asks get through). | C | S: longer life for a parked web card, or re-raise on a late tap. |

## Cannot be approved, and the safest alternative

| What | Why | Alternative |
|---|---|---|
| `never_merge` repos | The owner's own standing rule for a client repo. | Ask HQ in chat to remove the repo from the list (a `config_edit` card). |
| A file shaped like a credential in a publish; reads of SSH or cloud keys, HQ config and the approval key | Safety floor. | HQ names the file and line; credential reads point to `host_run` on the owner's computer, which asks. |
| GitHub App not installed on an organisation, or a token missing or expired | Only GitHub can grant it. | The message carries the install link, which opens on a phone. |
| Desktop pairing (six digits typed on the host) | Physical presence is the point. | The card opens the desktop app. |
| `phone_adb` operations outside its fixed list; reading a password's value or cookies in the browser | Deliberate allow-list. | None. |
| An old host that cannot update itself, no computer connected, an OS permission prompt | Needs the machine once. | Queue the work and say exactly what waits and for which computer. |
| The bash denylist (`rm -rf /`, `dd if=`, writing under `/etc`) | Never a good idea unasked. | `host_run` on a connected computer, which asks. |

## Keeping it closed

- A new refusal that the owner may override goes through `GovernedTool::ask_instead_note` or a card of
  its own, never a sentence that names another place.
- A tool that changes HQ itself has a row in `hq_core::self_management::TOOLS`. If its approval can
  arrive after the 60 s wait, the resume turn lists it (fix 1); the test
  `a_turn_an_answer_started_lists_the_tool_the_owner_approved` pins that.
- A new inbox card kind needs `approve` and `reject` in its `actions`, or the phone cannot answer it. A
  test that every server `actions` list is renderable on Android would catch the rest of this class
  (open row 14 and similar).
