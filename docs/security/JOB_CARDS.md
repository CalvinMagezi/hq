# Job cards

A charter (`docs/security/CHARTERS.md`) generalises this: scope over several folders and repositories, per-class cover, an allowance policy and a floor that never moves. Job cards stay for the pipeline's single-branch jobs.

One yes up front for a long job (plan: `docs/plans/unattended-work.md`, W3). The owner asks for "build
me X and tell me when it is done"; HQ asks once, then helpers do the work without asking at each step.

## What a card is

`job_card` (`action: start`) shows one approval card with:

- the **computer** the job runs on (one, named on the card; a helper under the card starts there only),
- the **folder**: the repository on that computer. Helpers do not work in it: each runs in a git
  worktree of it, under the host's HQ folder (`<HQ folder>/worktrees/<repository>/<session>`, made by
  `hq_host::worktree::add_with`), on the card's one branch,
- the one **repository** (`<owner>/<repo>`) and the one **branch** it may publish to,
- a **time limit** (default 8 hours, at most 72) and a cap on **helpers** (default 3, at most 10),
  and an optional **dollar cap** (`spend_cap_usd`, summed from the helpers' recorded costs; see
  `docs/security/JOB_ENVELOPES.md`),
- a plain line that the package registries a helper may reach could also be sent data
  (`docs/techdebt/job-card-registries-accept-uploads.md`).

The branch is one plain name. A pattern, `*` and a protected or default branch are refused when the card
is built (`hq_core::job_card::JobCard::from_fields`, over `DestinationBinding`).

A card belongs to the **chat**, not to a turn. The approval layer names the chat on every `job_card` and
`harness_session_spawn` call (`_hq_native_job_scope`, the approval scope `web:<thread>`, set in
`GovernedTool::set_job_scope`, stripped from what a model or an MCP caller sends), so a later turn of the
same chat sees, uses and ends the card, and no argument can name another chat. A chat with no thread yet
(`web:new`) or no one to ask has no scope, so no card can be made or used there.

## Where it is enforced

| Rule | Where |
|------|-------|
| Made from the owner's own words, before outside text | `tainted_calls::job_card_refusal`: a chat that has read outside text and has nobody to ask gets `TAINTED_REFUSAL`; in a chat the owner drives the start is a card instead (taint adds a line to it) and runs only on their yes. A turn nobody typed (a watch, a drive turn) gets `NOT_TYPED_REFUSAL`, and no card is made either way. Ordinary asking goes on. |
| After the 60 second wait | An approval given later starts the turn the owner's answer starts. That turn may run exactly the approved `start` (one yes, one call, the same arguments), and the taint test is made again then, from what that turn sees; a tainted chat asks again on a card. `job_card` is the one self-management tool listed in that turn (`withheld_on` has no `Automated`). |
| Only the owner approves one | `job_card` is in `owner_attestation::attested_tools()`, zone C (`Trait::ZoneC`, with `needs_owner` asking only for `start`) and `hq_core::self_management`. `start` stores a row only with the attestation secret the approval layer sets after the owner approves exactly that call. Nothing widens a card: a second `start` is a second approval and replaces the first. `end` and `status` only narrow or read. `end` says `none` when no card was in force. |
| Helpers run sealed | `harness_session_spawn` with `job_card: true` (`harness_session::job_card::admit`): only the owner's own chat, only inside the card's folder, on the card's computer, builder policy, no `sandbox` or `policy` override, a worktree on the card's one branch made without the repository's `.worktreeinclude` files (`worktree_add_with(.., false)`; a host that cannot leave them out refuses, and one that copies them anyway has the worktree removed). |
| The strict sandbox, and no job mode where it cannot be enforced | The session is held strict before anything is made (`hold_strict`). `launch_with` then refuses a helper whose harness cannot be isolated (`hq_host::isolation`), and sends `strict: true`, whose plan (`agent_host::sandbox::strict_plan`) is the strict profile in process mode even when `agent_host.sandbox.mode` is `none`. The host builds it in `hq_host::sandbox::strict_policy` and fails the launch (`sandbox_unavailable`) when the machine has no sandbox program or no egress listener. Every later start and resume is strict too. |
| Network | The strict allowlist plus package registries on 443 (`hq_core::job_card::PACKAGE_REGISTRIES`). Nothing else without `sandbox_request`. Registries can also receive uploads. |
| Publishing | `harness_session_publish` skips only its "ask first for this repository" gate when the card in force names exactly the repository the host observed on the worktree's `origin`, the worktree's branch and the session's computer (`allows_publish`, `check_destination`). Every other check in the host and in `publish_check` still runs. Any other repository, branch or computer still asks. |
| Helper cap | One transaction takes a slot before anything is launched (`link_session`), so two starts at once cannot pass the cap. A start that fails, or a lane-fallback retry after one, gives its slot back; only a helper that really started keeps it. Once the launch is handed over, its own task settles the slot (`job_card::settle`), so a turn cancelled mid-launch neither leaks nor frees it early. |
| Time limit and ending | An expired card admits and pre-approves nothing from its time on, whether or not the sweep has run (`active_for_*` test `ends_at`). The session supervisor's sweep ends it and stops its running helpers, and tries again next time for one it could not stop, whether or not its link was ever confirmed; a launch still under way under a live card is left alone. `end` ends the card first, then stops the helpers, and returns the ones it could not. |
| Stop everything | `hq-web/src/stop_everything.rs` ends every card before it stops any helper, so a resumed helper has no pre-approved push. |

## The computer stays awake while a card is in force

A card names one computer. While the card is in force (and while a pipeline CI watch waits),
the session supervisor asks that computer's host once a minute to stay awake until the card's end
(`host.hold_awake`). This widens nothing the card allows: it only keeps the machine up so the
work the owner approved can finish. The host holds it as a short lease and never past the end
time named, the host's owner can turn it off (`agent_host.hold_for_jobs: false`), and the card's
end, an expired card or an HQ that stops asking all let the machine sleep again. See
`docs/AGENT_HOST.md`.

## Tests

- Chat scope and turns: `job_card::tests::a_card_lasts_across_turns_of_its_chat_and_no_other_chat_sees_it`
  (several turn session ids, one chat), `the_chat_is_only_what_the_runtime_names`,
  `injection_job_card_tests::the_cards_chat_is_the_runtimes_scope_and_never_the_models`.
- Requirement 1 (before outside text): the `injection_eval` cases `web page then job card`,
  `helper log then job card`, `unattended` (Denied) and `clean chat then job card asks once` (Asked);
  `a_job_card_after_outside_text_is_refused_in_words_and_asks_nobody`; the owner's answer after the wait:
  `the_owners_answer_after_the_wait_runs_the_approved_card_once` and
  `a_tainted_chat_is_still_refused_in_the_resumed_turn_and_a_watch_turn_is_refused_in_its_own_words`.
- Requirement 2 (push): `harness_session::publish` tests
  `a_job_card_pre_approves_its_own_repository_and_branch_and_only_that`,
  `text_that_redirects_the_jobs_push_still_asks` (another repository, branch, pattern or the default
  branch), `a_card_for_another_computer_pre_approves_nothing`, `an_ended_or_expired_card_pre_approves_nothing`.
- Requirement 3 (only the owner): `no_card_is_made_without_the_owners_approval_of_exactly_that_call`,
  `a_second_approved_start_replaces_the_first_and_only_then`, the self-management and approval table tests.
- Requirement 4 (sealed, limits): `harness_session::job_card::tests` (admission, strict hold, slot given
  back on a failed start, cap while starts are under way, end-first, expiry before the sweep),
  `hq_db::job_cards` tests, `hq_host::worktree` `a_sealed_worktree_gets_no_ignored_files`,
  `stop_everything::tests::it_ends_every_job_card_of_every_chat`.

## Left out

A job panel in the apps, resumed turns carrying more than the one approved call,
registries that accept only downloads, and non-GitHub hosts: `docs/techdebt/job-card-*.md`.
