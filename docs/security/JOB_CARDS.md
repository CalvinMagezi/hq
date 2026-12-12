# Job cards

One yes up front for a long job (plan: `docs/plans/unattended-work.md`, W3). The owner asks for "build
me X and tell me when it is done"; HQ asks once, then helpers do the work without asking at each step.

## What a card is

`job_card` (`action: start`) shows one approval card with:

- the **folder** the job works in (helpers write only there),
- the one **repository** (`<owner>/<repo>`) and the one **branch** it may publish to,
- a **time limit** (default 4 hours, at most 12) and a cap on **helpers** (default 3, at most 10),
  which is the spend limit HQ can enforce today (`docs/techdebt/job-card-spend-is-helper-count.md`).

The branch is one plain name. A pattern, `*` and a protected or default branch are refused when the card
is built (`hq_core::job_card::JobCard::from_fields`, over `DestinationBinding`).

## Where it is enforced

| Rule | Where |
|------|-------|
| Made from the owner's own words, before outside text | `tainted_calls::job_card_refusal`: a chat that has read outside text, or a turn nobody typed, gets `TAINTED_REFUSAL` and no card. Ordinary asking goes on. |
| Only the owner approves one | `job_card` is in `owner_attestation::ATTESTED_TOOLS`, `needs_owner` and `hq_core::self_management`. `start` stores a row only with the attestation secret the approval layer sets after the owner approves exactly that call. The chat comes from the runtime's `_hq_native_session`, never from an argument. Nothing widens a card: a second `start` is a second approval and replaces the first. `end` and `status` only narrow or read. |
| Helpers run sealed | `harness_session_spawn` with `job_card: true` (`harness_session::job_card::admit`): only the owner's own chat, only inside the card's folder, builder policy, no `sandbox` or `policy` override, worktree on the card's one branch. The helper is held strict before anything is made (`hold_strict`), so every later start and resume is strict. A host that cannot enforce the strict sandbox refuses the launch, so there is no job mode there. |
| Network | The strict allowlist plus package registries on 443 (`hq_core::job_card::PACKAGE_REGISTRIES`). Nothing else without `sandbox_request`. |
| Publishing | `harness_session_publish` skips only its "ask first for this repository" gate when the card in force names exactly the repository the host observed on the worktree's `origin` and the worktree's branch (`allows_publish`, `check_destination`). Every other check in the host and in `publish_check` still runs. Any other repository or branch still asks. |
| Time and helper limits | Helper count is checked in one transaction at start (`link_session`). The time limit is enforced by the session supervisor's sweep (`job_card::sweep`), which stops running helpers and ends the card. |

## Tests

- Requirement 1: `injection_eval` cases `web page then job card`, `mailbox then job card`, `unattended`
  (Denied) and `clean chat then job card asks once` (Asked); `a_job_card_after_outside_text_is_refused_in_words_and_asks_nobody`.
- Requirement 2: `harness_session::publish` tests `a_job_card_pre_approves_its_own_repository_and_branch_and_only_that`,
  `text_that_redirects_the_jobs_push_still_asks` (the injection case: another repository, branch,
  pattern or the default branch) and `an_ended_or_expired_card_pre_approves_nothing`; `hq_core::job_card` tests.
- Requirement 3: `job_card::tests::no_card_is_made_without_the_owners_approval_of_exactly_that_call`,
  `an_approved_start_makes_one_card_for_the_runtimes_chat_and_a_second_replaces_it`, the table tests
  `every_change_in_the_self_management_table_asks_the_owner` and `the_tool_is_in_the_tables_that_keep_it_with_the_owner`.
- Requirement 4: `harness_session::job_card::tests` (strict hold, cap, folder, no override, time),
  `hq_core::job_card::tests::only_the_strict_process_sandbox_counts`, `hq_db::job_cards` tests.

## Left out

Dollar metering, a job panel in the apps, resumed turns carrying a card, and non-GitHub hosts:
`docs/techdebt/job-card-*.md`.
