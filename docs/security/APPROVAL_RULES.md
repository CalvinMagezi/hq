# Rules learned from approvals

"Always allow this here" (plan: `docs/plans/unattended-work.md`, W4a). After the owner has approved
the same push to the same branch of the same repository three times, the approval card offers a
rule. The owner's choice makes it. From then on that call runs with no card, until the owner
removes the rule, says No to the same thing once, presses Stop everything, or the week-one review
below ends it.

**The week-one review.** A rule made from a streak is not permanent. A week after it is made HQ
asks, with one inbox item, whether to keep it for good (Approve) or reset it (Reject). Reset removes
the rule and the approvals that earned it, so it is earned again by three more. A question nobody
answers does not make the rule permanent: three days after it was due the rule stops covering and
is reset (`removed_why = 'review_lapsed'`). A kept rule has no end date, is still listed, and is
still removed by the owner, by one No or by Stop everything. Rules made before reviews existed keep
the old month-idle lapse. Code: `hq-db/src/approval_rules/review.rs`, the hourly `rule-review`
daemon task; the cards' words come from `hq_core::rule_words`.

This is the local half. Copying rules between the owner's devices (W4b) is not built. The shape of
the data leaves room for it: a rule is keyed by repository, not by a folder path, and removing one
keeps its row marked removed, so a later sync can let a removal win over an older copy.

## What can offer a rule

An allow-list of two families, both `host_run`.

**Four local kinds in one folder.** `git add`, `git commit`, `git fetch` and `git switch`, each only
in the shapes `class::workspace_kind` already accepts (`rule::kind_candidate`, `KIND_LABELS`), on a
named computer in a plain folder. The rule names the computer and the folder as its project, the
kind as its destination, and covers exactly that: another folder, another computer or another kind
asks. Nothing that runs the project's own code (`cargo`, `npm`, `bun`, `go`, `make`, `pytest`),
nothing cloud, no push of any kind, no pull, merge, clone, cherry-pick, stash, `mkdir` or `touch`,
and none of the wrapped forms. It covers through `OwnerApproval::command_cover`, next to the chat's
own eight-hour "allow this kind here", with the same bounds: a turn with nobody to ask never runs
it, and like the chat's allow it holds after the chat read outside text, because what bounds it is
the kind. An approval counts only in a chat that read no outside text, on a turn the owner typed.
Tests: `host_run::rule::tests::every_other_kind_never_offers_a_rule` and the `a_kind_*` tests in
`governance/approval_rules_tests.rs`.

**One push shape.** `host_run` with the words exactly `git push origin <branch>`
(`crates/hq-tools/src/host_run/rule.rs`, `candidate`). The branch is a plain name that is not
protected and not under `hq/` (those already run with no card after the outbound check). Nothing is
on a denylist: a command offers a rule only by being this shape, so each of these is refused by
being absent, and a test lists them (`every_other_family_never_offers_a_rule`):

- force and delete in any spelling (`--force`, `-f`, `+branch`, `--force-with-lease`, `:branch`, `--delete`, `--mirror`);
- an upstream flag, a refspec (`a:b`), `HEAD`, another remote, a URL, an extra, missing or reordered word;
- wrapped forms: `env`, `sudo`, `sh -c`, `xargs`, `find -exec`, `command`, `nohup`, a path to git, `git -c alias...` and `git -c core.sshCommand=...`;
- shells, interpreters, installs, network tools, credential access, payments, deploys, deletes, `gh pr create|merge`, publishing.

Every other tool and shape asks as it did before and never offers a rule: a tool with no clear
shape and no destination does not offer one.

## What a rule names

Project, tool, shape and destination, all four, matched exactly (`hq_db::approval_rules`).

- **Project** is the repository (`<owner>/<repo>`) that `origin` names, read on the computer by the
  outbound check (`outbound::check_rule_push`), never taken from the model's words and never a
  folder path. A rule therefore holds for every clone and every computer of that repository.
- **Shape** is `git push`; **destination** is `<owner>/<repo>:<branch>`. Today `origin` is the only
  remote, so project and destination repository are the same.
- Another branch, another repository, `-u`, an extra word, another remote and another tool are not
  covered. They ask, and so do pushes held back by the outbound check (a credential in a commit, a
  hook, more than 100 commits, an unusual repository setting).

## How a rule is earned and used

1. A push that would ask is read on the computer. The governance layer
   (`governance/approval_rules.rs`) holds what it read in memory for that turn and call, and when
   the card is made writes it as the **candidate of that one inbox item**: the project and
   destination, and whether the approval counts. A candidate changes nothing. It belongs to the
   item, never to a key two cards share, so a later card (a sub-agent's, a driver's, one raised
   when the computer could not be read or after `origin` changed) has no candidate and offers
   nothing (`a_later_card_inherits_no_offer_from_an_offered_one`).
2. The owner's answer on their own channel counts it (`approval_rules_api::note_answer`). Only a
   candidate the outbound check cleared, on a turn the owner typed, in a chat that had read no
   outside text from the web, mail or a document (a soft local look does not stop it), counts.
3. The card after three counted approvals offers "Always allow pushing <destination>". Choosing it
   approves that call too and makes the rule (the store refuses a rule with fewer than three).
4. A later push covered by a rule is read again on the computer, and the rule is read from the store once more right before the push (`rule::vouch` and `rule::confirm`), so a revoke or Stop everything landing in between stops it. It runs only when the check is
   clean and `origin` names the rule's project, and then pushes the checked commit to the validated
   address. The tool re-checks (`execute`), so a commit or setting changed in between is caught.
5. Each use moves the end of the rule forward, never past the review: until the owner keeps it, a
   rule ends three days after its week-one review was due. A kept rule lapses only if the owner
   removes it.

## Requirements, and where each is held

| Requirement | Where | Test |
|-------------|-------|------|
| 1. Never offered for irreversible, paid, shell, interpreter, install, credential or network commands, wrapped or not | allow-list in `rule.rs` | `host_run::rule::tests::every_other_family_never_offers_a_rule`, `governance::approval_rules_tests::commands_outside_the_allow_list_leave_no_candidate` |
| 2. Covers exactly project, shape and destination | `approval_rules::covers` and `use_rule` (all four columns), `rule::candidate` (exact words) | `approval_rules::tests::a_rule_covers_exactly_its_project_tool_shape_and_destination`, `approval_rules_tests::a_rule_covers_exactly_its_project_shape_and_destination` |
| 3. Made only by the owner's answer | `note_answer` is the one maker; the store refuses fewer than three approvals; no tool names the store | `crates/hq-tools/tests/approval_rules_stay_with_the_owner.rs` (source scan, in the style of `adoption_stays_local.rs`), `approval_rules::tests::a_rule_cannot_be_made_before_three_approvals`, `approval_rules_api::tests::a_rule_is_made_only_from_a_card_that_offered_it_and_only_by_that_choice`, `host_run::tests::a_rule_marker_alone_runs_nothing`, `host_run::rule::tests::the_marker_is_a_reserved_key_the_model_and_connectors_cannot_send` |
| 4. After outside text, only a rule that fixes its destination applies | every rule fixes its destination; a destination not named, or a held-back push, asks | `approval_rules_tests::after_outside_text_a_rule_applies_only_to_its_fixed_destination` |
| 5. Unattended and driver turns, sub-agents and helpers neither use nor earn a rule; Stop everything removes rules | `consult` returns early; sub-agent copies have `rules_off`; helpers have no `host_run` | `approval_rules_tests::unattended_driver_and_sub_agent_turns_neither_use_nor_earn_a_rule`, `approval_rules_api::tests::stop_everything_removes_rules_and_keeps_the_record_of_the_removal` |
| 6. Every database or parse error asks | `covers` and `use_rule` return errors that callers turn into "ask"; a failed candidate write means no offer | `approval_rules_tests::a_store_that_fails_means_asking`, `approval_rules::tests::a_store_that_cannot_be_read_is_an_error_never_a_yes` |

Chat state uses the chat's key, not a turn's. The count and the rule belong to the project, and the
candidate is keyed by the approval key, which names the chat (`web:<thread>`), so a second turn of
the chat, or another chat, sees the same state. A removal takes effect on the next call: coverage is
one SQL statement (`use_rule`), with no cache. Tests with two turn ids in one chat:
`approval_rules_tests::a_rule_and_its_removal_belong_to_the_project_not_to_a_turn`,
`approval_rules_api::tests::three_approvals_in_any_turns_or_chats_earn_the_offer_and_the_owner_makes_the_rule`.

**One decline removes the rule, on every channel, and fails closed.** Four paths decline a card: the
web route (and the inbox answer it calls), the token link, `hq queue dismiss` and `hq queue clear
--all`. Each runs `approval_rules::decline_for_item_on` in the same SAVEPOINT as the state change
(`value_items::atomically`). The call removes the rule the card's candidate names and, from the
card's own call whether or not it had a candidate, every rule for that branch when the words are
exactly `git push origin <plain branch>`, and every rule for any other form of `git push` (`+a`,
`a:b`, `:a`, `HEAD:a`, `--force`, `env git push`, `sh -c`). If the exact removal fails it retires
every rule. If even that fails, the error is returned and the savepoint is rolled back, so the
card is still waiting and the owner can say No again: a decline cannot succeed while a rule it
should have removed survives. The web route also answers 500 on a repeat answer that still cannot
retire. "Plain branch" is `hq_core::publish_check::is_plain_branch_name`, the test a rule's
branch passes. Recording the decision for the W2 table stays best effort and never blocks a
decline. Tests: `approval_rules::tests::a_decline_*` and
`dismissing_everything_removes_the_rules_of_the_cards_it_dismisses` in `hq-db`,
`approval_rules_api::tests::one_decline_removes_the_rule_whichever_way_it_is_given` and
`a_card_with_no_candidate_offers_nothing_and_its_decline_still_removes_the_rule` in `hq-web`.

## Other rules a rule does not override

The push tripwire (a chat that read from a cloud account asks for every push), a read-only session
and a call the policy puts to the owner outright still ask. Such a card still names its candidate,
so a decline still removes the rule.

## Listing and removing

`hq rules list` and `hq rules remove <id>`, or `GET /api/approval-rules` and
`DELETE /api/approval-rules/{id}` behind the owner's web token. Stop everything removes every rule
(`removed_why` records `stop_everything`). A removed rule's row stays, marked removed.

## In the apps

The web chat card and the Android approval card offer the same button, "Always allow pushing
<destination>", exactly when the item's `metadata.approval.rule` is present, with the same note, and
answer with the same choice (`approve_rule`). On Android the chat slot, the Needs you list and the
details page all draw one card, so they share one button (`InboxWords.ruleDestination`). The app
sends its answer to `POST /api/notifications/{id}/action`, the same route the web uses, so it reaches
`note_answer` and the same checks (the card must have offered the rule, the store refuses fewer than
three counted approvals). The phone never decides an offer: it shows what HQ sent and nothing else.

The notification buttons (Decline, Allow once) never offer a rule. A notification does not show the
destination, the note or the three earlier approvals, and a button on a lock screen is not an
informed choice, so a rule can only be made on a full card in the app.

Android lists the live rules in Settings, Safety, Access ("Pushes HQ may do without asking"), with
the made, last used and lapse dates and a Remove for each (`GET /api/approval-rules`,
`DELETE /api/approval-rules/{id}`). A list that failed to load says so and is never drawn as "none";
a failed remove says the rule is still in place, and the list is read again either way. The web app
has no list yet.

## Left out

`docs/techdebt/approval-rules-push-only.md`: only two families (a push and four local git kinds), no
list in the web app, no sync between devices, project and destination share a repository for a push.
