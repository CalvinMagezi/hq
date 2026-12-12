# Unattended work: finish long jobs without watching the screen

Status: proposal, 2026-12-12. Written from reading the code, not from running the flows end to end.

## Goal

The owner asks for a piece of work, walks away, and comes back to it done, or done except for the few decisions that are really theirs. This covers commands on a computer, office files, the owner's other accounts and remote MCP tools.

## Where we are

- A call that needs a yes waits 60 seconds in the turn. After that the model is told to make the same call again once it is approved. Nothing restarts the turn on approval; the chat offers a "Keep going" button. One unanswered question can stop a job for hours.
- `host_run` runs reads, and build, test and git work inside work folders, with no card. Everything else asks each time, except workspace kinds (and, with the change now in progress, a narrow set of cloud CLI kinds) that the owner allows for one chat for 8 hours.
- A sandboxed helper can do far more unasked than `host_run`, which runs outside the sandbox with the computer's logins.
- Helpers stall too: a command their policy does not cover waits for the owner.
- There is no record of which commands raised cards, how they were answered or how long they waited, so rules cannot be designed from evidence.

## Principles

1. A question never stops the job; it stops only the step that depends on it.
2. Contain first, ask second. Inside a box with no logins and limited network, do not ask.
3. Ask at the edge: where work leaves HQ, cannot be undone, or costs money.
4. A model may make HQ more careful, never less, until it has earned it on recorded data.
5. Rules are made by the owner and computed by code. No tool a model can call writes one.
6. The record of decisions stays on the device (`docs/security/ADOPTION_DATA.md`).

## One scale for every tool

| Kind | Examples | Behaviour |
|------|----------|-----------|
| Look | read files, sheets, mail, status commands | run |
| Undoable | commit, office edit, move to trash | run, list in the job summary |
| Leaves HQ | push, pull request, send, share | ask until the owner has made a rule for that destination |
| Irreversible or costs money | force push, permanent delete, payment, production deploy | always ask |

The existing zones (`governance::owner_approval::zone_of`) stay; this scale says how a call inside zone B is treated.

## Workstreams

### W1. A question never stops the job

Applies to every asking tool: `host_run`, `google_workspace`, remote MCP tools, `office_file`, calendar changes and helper requests. It takes over the unstarted WP-6 (push, repeat, expiry message) of `quiet-autonomy.md`.

- When the 60 seconds pass, park the call (tool, arguments, digest, card) with the turn's next step, and let the model continue with work that does not depend on it.
- When the owner answers, start a turn in that chat with the answer, without a tap. Reuse what already starts turns unprompted (`routine_runner`'s `start_driver_turn`, the sub-agent follow-up, phase 2 of `2026-07-28-durable-long-running-turns.md`).
- What kind of turn that is decides whether this works. Under `OWNER_APPROVAL.md` a follow-up turn is unattended: it refuses every call that would ask, runs no `host_run` at all, and starts no helper after outside text, so the job would stall on its next step. The resumed turn therefore needs a third kind, "resumed by the owner's answer": it may park new requests and run what the chat would run unasked, and nothing more. One yes still runs exactly one call with exactly the approved arguments, so binding is unchanged. A parked call is checked again for taint and stored text before it runs.
- Batch waiting requests into one card with per-item yes and no. Keep the cap of 5 per chat.
- Push when the first request starts waiting, once more later, and post a thread message when a request expires.
- Done when: a test drives a turn that needs two approvals and one unrelated step; the unrelated step finishes, both approvals resume the job by themselves, and a decline is reported to the model.
- Risk: a resumed turn is a turn the owner did not type, so its new kind needs its own tests in the injection suite.
- Limit: this does not remove the wait. A request raised while the owner is away for six hours still waits six hours; only W3 and W4 remove requests.

### W2. Record every decision

- One local table: tool, command shape (program and subcommands, never argument values), folder class, taint source, verdict, seconds waited, how it was answered.
- `hq approvals stats` prints the top shapes. Nothing is sent anywhere.
- Done when: a week of use can answer "which ten shapes cost the most waiting".

### W3. Job cards and a sealed workspace

- For "build me X and tell me when it is done", one card up front: folder, what may leave (repository, branch, pull request), spend limit, time limit. The card is made from the owner's words before anything outside is read.
- The job runs in a sandboxed helper with the strict profile: no credentials, an egress allowlist with package registries, writes limited to the project. Installs, tests and commits inside it do not ask.
- Publishing goes through `harness_session_publish`, which already checks what leaves. The job card can pre-approve its own repository and the branch it names.
- The pieces exist (strict sandbox, the `builder` command policy, publish), so this is mostly routing long jobs to a helper.
- Long jobs stop using `host_run`; the chat starts a helper and reads its report.
- Done when: a new project is scaffolded, installed, tested and committed with one card at the start and no other, on a clean machine.
- Does not depend on W1 to start. Open question: which hosts have a sandbox strong enough (`docs/security/BASH_SANDBOX.md`).
- Built so far (2026-12-12): the card, sealed helpers and the push pre-approval, in `docs/security/JOB_CARDS.md`. Not built: dollar metering, an app panel, resumed turns carrying a card.

### W4. Rules learned by suggestion

- Covers every tool above, with a recipient or destination in place of a branch where it has one.
- After three approvals of the same shape in the same project, the card offers "always allow this here". Precedent: the third approval of a web site offers the whole site (`hq_db::fetch_sites`).
- A rule names project, shape and destination (repository and branch pattern, or recipient). It expires if unused, is listed and revocable, and one decline removes it.
- Never offered for the irreversible row, shells, interpreters, installs, credential access or network tools.
- A rule for something that leaves HQ does not apply after outside text unless its destination is fixed by the rule.
- Done when: table tests show each excluded family never offers a rule, and a rule for one destination does not cover another.
- Depends on W2 for the shapes.
- Built so far (2026-12-12), W4a, the local half: one shape (`git push origin <branch>`), project keyed by repository, destination fixed, expiry when unused, list and revoke, one No removes it, Stop everything removes all. `docs/security/APPROVAL_RULES.md`. Not built: any other tool or shape, cross-device sync (W4b), an app list, the Android card.

### W5. An on-device classifier (research, then decide)

Finding, 2026-12-12: nearest-neighbour voting over the embedder HQ already ships (`potion-base-8M`, a static Model2Vec model) cannot decide whether a command is safe. A small probe classified 67 held-out commands by their nearest neighbours among 97 labelled ones:

| Setting | Safe commands allowed | Risky commands allowed |
|---------|----------------------|------------------------|
| 2 of 3 neighbours safe | 28 of 34 | 6 of 33 |
| 3 of 3 neighbours safe | 11 of 34 | 2 of 33 |
| 5 of 5 neighbours safe | 3 of 34 | 0 of 33 |

It let through deletes such as `shred -u` and `git checkout -- .`. The samples were written by hand and are few, so the numbers are indicative; other methods over the same vectors were not tried, but the limit is in what the model is: it averages word vectors, so one flag or verb that reverses the meaning barely moves it.

What follows:

- Use it only to add caution: "this looks like something you declined" may raise a card, never skip one.
- To allow, a model must beat the rules on recorded decisions (W2) plus an adversarial set, with no risky command allowed. Candidates, all on device: a small fine-tuned encoder on command text (tens of MB, feasible on a phone, needs training data); a 1B to 3B local language model on a computer host (too heavy for a low-memory phone); a model on the owner's computer reached over the bridge (shared compute, which is opt-in and costs that computer memory). None of these sends the command to a cloud model.
- Order of judging: fixed rules, then the owner's rules, then the model. The model never sees page text or the model's reasoning, only the parsed command, folder class and the owner's job card.
- Done when: an evaluation harness runs offline in CI with a fixed set and reports both error rates for any candidate.

## Containing injected text

Outside text (a web page, mail, a document, another agent's output, a note an agent wrote) can tell the model to do something. HQ already assumes the model may obey and limits the effects (`docs/security/PROMPT_INJECTION.md`). Unattended work and standing rules raise the stakes, because fewer effects wait for a person.

The test for any path: does it combine (a) outside text, (b) private data or logins, and (c) a way out or a lasting change, with no person in between? Any two are acceptable. All three need a gate.

| Where | Has (a) | Has (b) | Has (c) | Control |
|-------|---------|---------|---------|---------|
| Owner chat after a web read | yes | yes | yes | cards at the edge (today) |
| `host_run` unasked reads followed by unasked git work | possible | yes | narrow | extend the push tripwire from cloud reads to any read after outside text (W6) |
| Sandboxed job (W3) | yes | no | allowlist only | keep logins out; publish is checked |
| Standing rule (W4) | yes | yes | yes | destination fixed by the rule; content scanned for credentials on the way out |
| Parked and resumed call (W1) | yes | yes | yes | bound to exact arguments; re-checked at run time |

### W6. Containment follows the job

Built so far (2026-12-12): the one outbound check, the unasked `host_run` push routed through it, the destination binding type (`hq_core::publish_check::DestinationBinding`) and injection cases for the `host_run` row. Not built: job cards, rules, label carriers, the reader without hands, `drive_after_untrusted_reads`, and the tripwire for any read after outside text.

- Fix the plan before reading: the job card lists what may leave and where. Outside text read later can change what the job writes, not where it can send it. This is the control-flow idea of [CaMeL](https://arxiv.org/abs/2503.18813) in a coarse form.
- Every way out goes through one check: destination allowed, and content scanned for credential shapes, `host_run` pushes included.
- Carriers keep their label: task text, summaries, helper reports and notes an agent wrote stay marked as outside text when a later job reads them. Known gaps are listed under "Limits" in `PROMPT_INJECTION.md`.
- Reader without hands: pages and mail are read by a call with no tools that returns only structured fields, where the job allows it.
- Revisit `agent_host.drive_after_untrusted_reads` (on by default) before rules or auto-resume widen what a driven helper can do.
- Done when: the injection eval suite has a case for each row above, including a page that tries to redirect a push and one that tries to use a standing rule.

No model or filter is relied on to detect injection. [Published work](https://simonwillison.net/2025/nov/2/new-prompt-injection-papers) reports adaptive attacks beating detection defences.

## Order

1. W3 and W1. W3 removes most questions from a long build and mostly reuses what exists. W1 shortens the wait for the questions that remain. W2 goes in with them to start the evidence.
2. W6's one outbound check and destination binding, before W3 pre-approves any publishing and before W4.
3. W4.
4. W5 once W2 has a few weeks of data.

## Decided by the owner, 2026-12-12

- A resumed turn carries on with the whole job. It gets no new permissions: the approved call runs, further asking calls are parked, and everything else follows the chat's normal rules.
- A job card may pre-approve pushing to the job's own branch, and no other. This ships only after the outbound check in W6.
- Learned rules sync across the owner's devices. A rule is keyed by project (the repository), not by a folder path on one computer, so it applies on every connected computer and from every app. Where the owner runs more than one HQ, rules are copied only over the paired bridge; a removal wins over an older copy, and no model or tool can write or send one.
