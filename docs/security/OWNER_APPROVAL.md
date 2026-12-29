# Owner approval in chat sessions

In the default permission mode, a chat the owner drives asks the owner before a tool call that
changes things outside the vault and tasks. The call waits until the owner approves exactly that
tool with exactly those arguments in their inbox (web app, web push, phone app).

## Where it applies

| Session | Asks the owner |
|---------|----------------|
| Web chat, an owner turn | Yes |
| Telegram and Discord chat turns | Yes |
| Sub-agents a chat starts (`spawn_subagents`), at any depth | Yes, under the chat's approvals |
| `hq_ask` from an MCP client | No. A connector's full ask is one card, and that yes covers the reply's own calls (sends, files, commands), which the card says. Calls that always ask (`host_run` and the like) are refused, and no ask can change HQ's settings, skills, slash commands or watches |
| `hq chat` in a terminal | Not yet (see below) |
| Daemon tasks, `/watch` firings, web chat Drive and follow-up turns, task verification | No |
| A web chat turn the owner's answer to a parked request started | Yes, and a new asking call parks (below) |
| Coding agents already running in the host | No. Starting one asks (below); after that its dialogs follow its command policy (`docs/AGENT_SESSIONS.md`) |

A session with no approval store (`owner_approval: None` in `NativeHqHooks`) never asks: until it
reads outside text its calls run as they would with `governance.ask_owner: false`. That is why the
turns in the "No" rows are limited before they start instead. Once such a session has read outside
text (it is tainted, `PROMPT_INJECTION.md`) it never starts, briefs or types into a coding agent,
and an unattended one (`/watch` firings, Drive and follow-up turns, marked
`NativeHqHooks::unattended`) refuses every call that would ask in a chat. In a web chat it does not
stop there: the call goes on a card in the owner's inbox and is parked (`park_raiser.rs`, at most three
cards per turn, one per exact call), and the owner's yes resumes the chat. In any other chat it leaves
an item in the owner's inbox saying what it left for them. A watch can only be set by the owner: Telegram and Discord answer
nobody else, and `watch_create` asks the owner in a chat. Before every firing and every sub-agent follow-up
turn the relay checks again that the chat is the owner's, and stops a watch (or hands the
follow-up to the owner's inbox) when it is not.

Only `PermissionMode::Default` asks. `accept-edits` (the `workspace-write` preset), `read-only`,
`plan` and `bypass` behave as before. In Telegram and Discord, `/permission workspace-write` pins a
chat to a mode that does not ask. `governance.ask_owner: false` in `~/.hq/config.yaml` turns it
off everywhere.

## Which calls ask

`needs_owner` in `crates/hq-agent/src/governance/owner_approval.rs`:

- files and commands on the machine: `bash`, `write_file`, `edit_file`, `rollback_file`, `file_edit_batch`
- git and GitHub: `git_commit`, `git_pr`, `github_write`
- HQ itself: `config_edit` (except `get`), `task_lifecycle_set` (except `get`; it sets six task keys, and writes only once the approval layer hands the tool this process's secret, so a session with nobody to ask, or a caller that guesses the argument, changes nothing), `self_update_install`, `self_update_rollback`, `skill_manage`, `slash_command_manage`, `task_delete`
- scheduling an unattended turn: `watch_create`. A watch firing runs later with the owner's tools
  and nobody to ask, so the model (or text it read) setting one up is asked about once, here
- installing coding helpers and opening their sign-in on a computer (`helper_setup` with `setup`, `install` or `login`): one approval for the whole batch, asked in every mode but bypass; `docs/HELPER_SETUP.md`
- other machines and agents: `host_add`, `host_send`, and starting a coding agent (`harness_session_spawn`, `work_intake`, `agent_delegate`), which is as strong as `bash`. Steering an agent already started (`harness_session_send`, `harness_session_answer`) does not ask in a clean session; see below for a tainted one
- a line typed into a terminal HQ keeps open on one of the owner's computers (`host_terminal`): the computer, the terminal and the whole text, bound to the approval by `_hq_native_host_terminal`. An allow (`approve_pattern`, kind `typing`) covers one terminal on one computer for eight hours. It never covers what `host_terminal::asks_every_time` names, it pauses while the chat holds text from beyond the owner's own computers (`TaintTracker::read_beyond_own_computers`), and Stop everything takes it back and closes the terminal. See "A terminal that stays open" in `docs/AGENT_HOST.md`;
- a file put on one of the owner's computers (`host_file`) that replaces one, or goes outside the owner's own folders or among programs and settings (`host_file::asks`); and any `put` while the chat holds text from beyond the owner's own computers. Governance sets `_hq_native_host_file` for every `put` it lets through, with or without a card, and the tool writes nothing without it;
- a command on one of the owner's computers (`host_run`): the computer, the folder and the command as a list of words, shown verbatim on the card with each word quoted so no two commands look alike. Like the calendar changes it asks in every mode but bypass and in a clean chat, except for a fixed set of read-only looks (`which`, `--version`, `--help`, `ls`/`cat`/`head`, and `sed -n` printing numbered lines, inside a project folder or named in full under a home folder, `git status|log|diff`, `gh ... view|list|status`: `crates/hq-tools/src/host_run/probe.rs`) that run with no card in the owner's own chat (`which`, `--version` and `--help` also after it read outside text; the ones that read files, history or GitHub only before it, except that a chat whose only outside text came from an earlier local look (`ls`, `cat`, `head`, `sed -n`, `git ...`, never `gh`) taints softly, `taint::SOFT_SOURCE`, and still lets another local look run: any other source replaces the soft one, for the rest of the turn and in the next turn's stamp), and that ask like any command otherwise. A turn HQ started by itself (no one to ask) runs what a typed turn runs with no card: those looks, `gh` included, sealed commands, and project commands in a work folder. It runs no cloud read and no push; anything else goes on a card for the owner. It is refused to a helper, a team or a connector. The tool runs only with a marker the governance layer sets after spending an approval of exactly those arguments, so another word, folder or computer needs its own approval and one approval is one run, except that the owner can allow one workspace kind (`git commit`, `cargo test`, ...) in one folder on one computer for one chat for 8 hours (`owner_command_grants`); a cloud command from a short list of programs can be allowed by its exact label (below); every other sensitive command (a push outside `hq/`, delete, anything that runs another program) never gets that offer. Secrets on the command line are refused before any card, and what it prints taints the chat like other outside text. `docs/AGENT_HOST.md`, "Running a command from chat"
- moving an office file's original to the trash: `office_file` with `action: confirm` (the HQ Suite; the original stays recoverable for 30 days, and `status`, `shrink`, `abandon` and `undo` never ask)
- exports to a path: `convert_from_markdown`, `vault_export` and `vault_export_pdf` when given `output`
- the owner's other accounts: `google_workspace` and the tools of remote MCP servers (`remote_mcp:`) when they send, share, delete or cannot be told (see "Connected tools")
- starting a helper with its sandbox lifted (`harness_session_spawn` with `sandbox: off` or `none`). Like the calendar changes it asks in every mode but bypass and in a clean chat, and with no approval store it does not run; the card carries the level, folder, task, policy and reason, and says first when the chat had read outside text. The tool also refuses it without a marker the governance layer sets only after spending an approval of exactly that call. `docs/AGENT_SESSIONS.md`, "Starting a helper unsandboxed"
- the owner's phone calendar: `calendar_update_event` and `calendar_delete_event`. Unlike the rest of
  this list they ask in every permission mode but bypass, and a clean chat is no exception
  (`always_ask_reason` in `tainted_calls.rs`, wording from `hq_tools::calendar::describe_modification`).
  The card shows the exact arguments (the event link, its title and start as listed, the new
  values) and a line such as "If approved, it would change the event "Dentist" on the owner's phone
  calendar: start to 2026-02-11T16:00." The digest covers every argument, so an approval is for this
  event and this change only. With no approval store they do not run. Creating an event
  (`calendar_create_event`) still asks only once the turn is tainted.

### Connected tools

A call to a remote MCP server (`<name>_call`) is judged by `hq_tool_api::connected`:

| Kind | What it covers | In the owner's own chat |
|------|----------------|-------------------------|
| Looks | get, list, search, read, a service's own list of tools | runs |
| Saves | folders, labels, moving, archiving, drafts, the owner's own tasks and pages | runs |
| Acts | sending, sharing, commenting, inviting, deleting (to the trash too), forwarding rules, accounts, keys, spending, anything that sends or deletes later by itself, and whatever HQ cannot tell | asks |

1. **The tool's name is read first.** Services often leave the label out, and some set it wrong: a
   `sendEmail` labelled read-only still asks, and a `listTools` with no label runs.
2. **The server's label decides only where the name does not** (`readOnlyHint: true`, or
   `destructiveHint: false` for a save). It is kept from the last `<name>_discover`. A name with no verb
   HQ knows and no label asks.
3. **Then the arguments.** A tool that runs another (`executeTools`, `hq_call`) goes as far as the tool
   named inside it. An `action` or `method` that deletes, a person named in a save (an assignee, a guest,
   "@sam"), and SQL that changes something all ask. So does a save that goes out, now or later:
   `send: true`, a schedule (`isSchedule`, `scheduleTime`), `status: "publish"` or `draft: false`.
4. **What a save leaves behind.** Clean-up jobs, schedules, workflows and report generators keep
   working with nobody there, and a signature or a display name goes out on later mail. Adding or
   changing one asks.

Whether a page or a project is already shared with others cannot be told from a call, so a save there runs.

A chat that has read outside text is no different (`remote_mcp_reason` in
`crates/hq-agent/src/governance/tainted_calls.rs`): reading a mailbox is outside text, so asking for that
alone would ask at every step. What a look or a save carries goes only to the service the owner signed in
to. The exception is a web address the chat made up, given to a tool as a field of its own: that asks.
On a turn with nobody to ask, after outside text, a look runs and a save does not.

**Files and earlier sends** (`hq_tools::connected_work`). An agent cannot retype a file into a call, so it
writes `{"$hq_file": "<vault path>"}` where the tool wants the bytes in base64, and HQ puts them there. A
file in `_data`, another private folder, a hidden folder or outside the vault is refused. A caller from
outside needs `vault_read` and the folder rules (`docs/security/EGRESS.md`) for that path, and both are
checked before anyone is asked. The card lists each file by name, vault path and size, also when a later
send names only the handle an upload returned, and says `-` for a file HQ never saw. An approval is bound
to the file's hash: if it changes, nothing is sent. Every call that acts is written down with who made it,
whom it reached and which files went (`sent_log`), and a card for a send that already went out in the last
seven days says so ("Already done: ..."). That line is a warning, not a block: the owner decides.

A call that names a file always asks first, also a save that would otherwise run without a card, such as
an upload to the owner's own mail or drive. A file from the vault leaves HQ only on a yes.

The card says what happens in words ("HQ wants to send an email in Zoho") with the call's own facts under
it, and the exact call under Details. An app connected from outside is held to the level the
owner set for it (`docs/security/LOCKBOX.md`, "Levels"). For a tool used without a sign-in from the Lockbox
there is no level, so there it asks for every call (`needs_owner_confirmation` in
`crates/hq-mcp/src/gateway.rs`). Set
`remote_mcp_ask: all` (or `HQ_GOVERNANCE__REMOTE_MCP_ASK=all`) to ask for every call. The names and labels
come from the server you configured, so only connect servers you trust.

Reads never ask, and neither do notes and tasks, which the owner can undo from the vault and the
task history.

Once the session has read outside text, a few more calls ask, in every permission mode but bypass
(`tainted_reason` in `crates/hq-agent/src/governance/tainted_calls.rs`): `harness_session_send`,
and the calls the zones list. `web_search` never asks, and `web_fetch` asks only for an address the
model wrote that may hold something of the owner's: a key, a mailbox, a code, a long number. One that is
only wordy is refused, so the model searches instead, and so is a search above 300 characters (`web_refusal`, `PROMPT_INJECTION.md` rule 4).
A tainted turn may type
into or answer only a coding agent its own web chat watches. The reasoning is in
`PROMPT_INJECTION.md`, rules 4 and 5. This list is narrower than the claude.ai connector's (`connector_confirm_tools()` in
`crates/hq-mcp/src/gateway.rs`), which also guards reads because its caller is remote.

## What a rule would refuse, put to the owner instead

A call that a rule stops only because the chat read outside text (a command that opens a network
connection, a project secret such as `.env`, a model change, a web address that may hold something of theirs) or
because it names a folder outside the ones HQ uses on its own, is not refused in a chat the owner
drives: it waits on a card like any other call, opening with a line that says why it is there.
The approval is the same one-call approval as above. Not offered: credential material HQ keeps
for itself (SSH and cloud keys, HQ's config and approval key), calls on an unattended turn, and
sessions with no approval store. Code: `injection_verdict` in `governance/injection.rs`,
`ask_instead_note` in `governance/governed_tool.rs`, `check_asked_noted` in `owner_approval.rs`.

A session in read-only mode (`PermissionMode::DontAsk`) does the same: a call that changes
something is put to the owner on a card that says the session is read-only and runs exactly as
shown, instead of the flat "not permitted in DontAsk mode". With nobody to ask (unattended, or no
approval store) the refusal stands. Code: `read_only_mode_note` in `governance/governed_tool.rs`.

## HQ asking on its own (`ask_owner`)

Most calls run without a card. When HQ needs the owner's decision (their goal, done criteria or
scope is unclear, a choice is theirs, or helpers finished and it proposes next steps) it calls
`ask_owner` with 1 to 3 questions, each with 2 to 4 options (`hq_core::ask` holds every limit).
The apps always add "Other" with free text. The card is a value item in this chat's approval
namespace (key `owner-approval:<scope>:ask_owner:<id>`), so it shows inline in the chat and in the
Inbox, and its questions and answers live in `owner_asks` (`sql/230_owner_asks.sql`,
`hq_db::owner_asks`).

- **Parks.** The tool waits up to 60 seconds in the turn. If unanswered it parks (the same
  `parked_calls` row an approval gets, tool `ask_owner`) and the turn ends cleanly; the owner's
  answer starts an `owner_resume` turn whose prompt carries the structured answers. A dismissal
  starts one too and tells the model not to ask again in other words. An ask nobody answers for 24
  hours is said in the chat. A chat nothing can resume (`web:new`, a relay chat) is told "waiting"
  and reads the answer with `action: check`.
- **Unattended turns may ask.** The tool never blocks, so it raises the card and parks at once.
  Every ask in a chat counts toward `MAX_PARKED_PER_CHAT` (15); an ask over it is refused and
  leaves no card.
- **Answering.** `POST /api/asks/{ask_id}/answer` with `{answers: {<question id>: {options: [...],
  other?: text}}}` checks every question (single choice: exactly one option or typed text; multiple
  choice: at least one), stores the answers once and signs the card. `POST /api/asks/{ask_id}/snooze`
  sets it aside (default 4 hours, at most 24) and keeps it open. A plain `approve` of an ask card
  is refused; `dismiss` is allowed. The Inbox item carries `metadata.ask` and no `metadata.approval`.
- **A sentence for the chat.** The reply to an answer may add `send` (one plain sentence, written from the
  owner's side) and `refused` (why nothing was done; then `send` is ignored). Every app sends `send` itself,
  once, as the owner's own message in the one chat under client id `local-ask-<ask_id>` (HQ drops a repeat), whether
  the answer came from the card, a notice button, the Today widget or the watch. The server returns `send` only
  from the call that records the answer, never on the 409. The sentence arrives in the chat as the owner's own
  words, so the server builds it from fixed words and the owner's choice, never from the ask's own text (a
  model wrote that), and no model call can reach the route that returns it.
- **Typed text is the owner's words,** quoted to the model as theirs, never as HQ's instruction.
- **Risk is worked out by HQ.** Any sensitive word in the ask (`quick_replies::is_sensitive`: money,
  delete, publish, access, credentials) makes it R2 whatever the model says; the model may only say
  R0 or R1. An R2 ask is shown in full but has no lock-screen button. `default_after` (HQ takes the
  recommended option after three unanswered tries) is accepted only on a single-choice, R0 ask; the
  pulse (`hq_web::pulse::asks`) takes it half an hour after the third try, by answering through the same
  answer path the owner uses, with a ledger row first so the resume turn is told "HQ chose, not the
  owner" and the return card counts it.
- **An answer approves nothing else.** No gate reads an `ask_owner` key, `needs_owner` is false for
  the tool, and a test checks that an answer leaves every other call's gate at Ask. A sensitive
  option still raises its own approval card when the model acts on it.
- It shares the waiting cap with approval cards while it waits inside the turn; once parked it is
  outside that cap, like any parked call.

`owner_ask` (a yes or no question) remains for a release as an alias: it builds an ask with the
options `yes` and `no` and keeps its old reply (`answer`: yes, no, waiting, expired), reading a
dismissal as no.

## A sign-in that waits for your phone (`sign_in_wait`)

Work HQ drives in the owner's Chrome can reach a two-factor step: a number to type into an
authenticator app, or a Yes to tap. `sign_in_wait` (registered only where the chat has the browser
and can put cards up) reads that number from the page, puts it on an `ask_owner` card with "Send a
new one" and "Stop", watches the page and returns when it moves on, so the job carries on by itself.

- **Nothing is approved in HQ.** The sign-in is approved in the authenticator. HQ presses nothing to
  get there, and it never sends a new request unless the owner taps for one (repeated prompts are how
  people are talked into approving a sign-in that is not theirs). A request that was turned down or
  ran out leaves a parked card with "Try again".
- **Only known sign-in pages.** The number is read from Microsoft, Google and GitHub sign-in
  addresses (`hq_core::sign_in_prompt`), so another page cannot put a number on the owner's phone
  under one of those names. Any other site uses `ask_owner`.
- **Where the number goes.** Only into the card (`metadata.ask.sign_in.number`): never a title, a
  notification line, web push, a relay or the model's reply. On the phone the notice is private (the
  lock screen shows general words), stays off the watch, and its buttons ask for the unlock. Any app
  the owner gave notification access to can read it, as it can read any notice.
- **It does not outlive the moment.** The card is withdrawn when the page moves on, the number
  changes, the request ends or the reply is stopped, and lapses by itself a few minutes later.
- **Quiet hours.** This card buzzes through them: it belongs to a sign-in HQ is making right now.

## HQ closing a card it no longer needs

A card leaves Needs you without the owner touching it in two cases (`governance/card_close.rs`,
`hq_db::card_withdraw`):

- **The call went ahead anyway.** A rule, a folder allow, a charter, walk-away or a mode that does
  not ask let exactly that call run, so its waiting card and parked call are closed. A helper start
  narrowed for outside text does not count: it is not what the card would have run.
- **HQ answered it itself.** `ask_owner` has `open` (the cards still waiting) and `withdraw` (one of
  them, with a line saying why). While anything waits, the turn's note lists it, so an answer typed
  into the chat, or found while working, closes the card.

Closing is the opposite of answering. The item goes to `expired` with
`hq_cleared:withdrawn: <why>`: it is not a decline (the same call may ask again), it signs and spends
no approval, and nothing runs because of it. An answer the owner gave first stands. Only cards under
the owner's chat approval prefixes are reachable, never a sign-in, a connector, a helper's request or
another chat's card. Activity shows it under "No longer waiting" and Restore brings it back, with its
parked call. Terminal dialogs of helpers close themselves once the helper moves on (unchanged).

## Folder allow

An approval card for a command or an edit offers "Allow <folder> for this chat". Answering it
approves that call and allows the folder for this chat for eight hours: its later edits inside the
folder, and its shell commands, run without asking. The owner sees the folder spelled out on the
card, and can list and stop each allowed folder in the chat's details.

- **The folder comes from the call, never from the model or the request.** An edit names it by
  path (the git repository around the file, else its folder); a command by the `cd <dir>` it
  starts with, written plainly (no variable, substitution or glob). A call that names none offers
  none (`governance/folder_scope.rs`, `candidate_folder`).
- **Some folders can never be allowed:** `/`, the home folder or one that contains it, system
  and scratch folders, any dot-folder under home, HQ's own configuration folder, the vault.
- **Edits** are covered when every resolved path (`..` and links followed) stays inside an
  allowed folder.
- **Shell commands** are not read; they are confined. A covered command runs with its sandbox
  writing only the allowed folders and scratch space (`BashSettings::confined_to`, the reserved
  `_hq_confine_roots` argument that only governance sets and that can only narrow). Where no
  sandbox exists on the machine the command asks as usual.
- **It never clears the other asks.** A session that has read outside text gets no folder
  allow at all, and a call a tainted session or a calendar change asks about still asks.
- **Per chat, written only by the owner.** Grants are rows in `owner_folder_grants`, keyed by the
  chat scope; the answer route writes them, archiving the chat revokes them, and no tool reaches
  either. Each use is counted and shown.
- **A nudge.** From the third approval request for commands and edits in thirty minutes, the card
  says so and offers helpers, and the model is told to offer the folder allow or a helper
  (`STREAK_NUDGE_AT`). Setting helpers up: `docs/HELPER_SETUP.md`.

## Commands nobody listed

The rule for a card is: it cannot be undone, or it reaches somebody other than the owner. A list of
safe spellings cannot say that, so what is on no list is held to it by the wall it runs in
(`crates/hq-tools/src/host_run/everyday.rs`). Four kinds run with no card in a chat the owner is in:

- **Work** in a work folder, with a restore point before a delete, move or reset.
- **A private save** in the owner's own Drive, once Google says nobody else can see the file.
- **A push only the owner can see** (`own_repo.rs`): one feature branch to `origin`, or a
  `gh pr create` that names no reviewer, in a private repository that belongs to a person and has no
  other collaborator and no open invitation. GitHub is asked each time, and no answer means a card.
  What a push sends goes through the outbound check first and again right before it goes, so a key,
  a workflow file or a protected branch still asks, and so does any push once the chat read a cloud
  account. The pull request runs behind the wall that leaves `gh` its login.
  **HQ's own repository** (`agent_host.update.repo`) is public and is let through as well, for a push
  only: the owner said yes to that one. The outbound check then also looks for private details in the
  commit messages and added lines (`hq_core::private_details`, the shapes the personal-data scan in CI
  uses, plus phone numbers and the owner's names from the settings), for every push there that
  raises no card. A chat with hard outside text in view still asks, because no list of shapes knows a private
  sentence from any other. The commit author's own name and email are not looked at.
- **Sealed**: anything else that can be of use without sending or signing in. In a git project in a
  work folder the wall has one opening (`ExecWall::Project`, `everyday::Changes`): the project
  folder, after a restore point was taken. What a restore point does not hold stays closed for
  writing: git's own files, what git ignores, a repository inside the project, a file also linked
  from outside it, and the hook and settings files the helper wall protects. One of those the
  command makes new gets another name when it ends (`crates/hq-host/src/planted.rs`). A command that is there to write does not run when no
  point can be kept or the computer cannot make that wall; any other runs with no opening at all.
  Its words are read only to spare a run that must fail, such as a copy to another folder. The wall
  is what holds.

Only governance marks a call as one of these (`_hq_native_sealed`, `_hq_native_private_save`,
`_hq_native_own_repo` and the rule marker, each bound to the arguments; a caller's own is stripped), after the owner's allows and before the card. A
sealed run fails closed: no wall, no run. Its output counts as outside text, softly, so what could
carry it off the computer still asks. A turn HQ started by itself gets project work and sealed
runs (no cloud command), and none of the private save, the own-repository push or the rules.

What this does not hold back: work in a project runs the project's own code with the network on, as
a test or a build always did, so a chat that read hostile text could have HQ write a script and run
it. The wall hides logins and HQ's own files from it, not the project.

## Cloud commands and the push tripwire

Three narrow rules for commands on a computer that talk to a cloud account as the owner
(`crates/hq-tools/src/host_run/cloud.rs`). None of them is a workspace command, so none runs
unasked in a work folder, and none runs on a turn with nobody to ask (strict reads included).

- **Strict reads, no card (attended chat only).** Probes like `gh ... view`, and tainting the
  chat the same way (hard, under `host_run`): `gws <service> ... get|list` with only `--params
  <json object>`, `--format json|table|csv|yaml` and `--page-all`; `az` with the groups `group`,
  `resource`, `account`, `vm` and `webapp` and the verbs `show` or `list`, a few plain flags, and no
  word containing config, settings, key, secret, token, connection, credential, password or
  profile; `kubectl get` over an allowlist of resource types (never secrets or configmaps, not in a
  comma list, not as `type/name`), with `-n`, `-A`, `-l` and `-o wide|name` only (no `-f`, `--raw`,
  `--kubeconfig`, `-w`); `vercel ls|list`, `projects ls|list` and `domains ls`. No env, token or log
  commands. A flag nobody listed means the command is not a read and asks.
- **Allow this kind here, for programs HQ does not know.** The card's existing "allow this kind
  here" offer (`approve_pattern`) also covers a command of `gws`, `az`, `gcloud`, `aws`, `vercel`,
  `supabase` or `kubectl`, but only from a list of what may be allowed (`cloud::grant_label`):
  - **Reads:** the last subcommand word (every word before the first flag) is `get`, `list`,
    `show`, `describe` or `search`, or starts with `get-`, `list-` or `describe-`, and no
    subcommand word names a change (`create`, `add`, `set`, `push`, `promote`, `binding`, ...). The
    label is the program and those words, such as `aws ec2 describe-instances`.
  - **Writes, one kind only:** `gws sheets|docs|slides ... update|append` (the camelCase
    `batchUpdate` stays out) with a `--params` that is one JSON object holding the destination id
    (`spreadsheetId`, `documentId` or `presentationId`, once, a plain Google file id). The id is part
    of the label, so an allow covers that one file and the same command on another file asks again.
    This matters because allows hold in a chat that has read outside text: the destination is fixed
    by the owner's yes, not by the model. No id means no allow. A sheet write must also say
    `"valueInputOption":"RAW"`: a formula such as `IMPORTDATA` would make Google fetch an address
    of the writer's choosing, sending the sheet's contents out.
  - **Everything else asks every time**, including sharing, mail filters, role and IAM changes,
    database pushes, promotions, and every `stripe` command (not on the list at all).
  An allow matches its exact label only, in the same chat, computer and folder, for eight hours
  (`owner_command_grants`), and the card says so in words. The older refusals stay as a second
  layer: a destructive or sending word (delete, remove, rm, destroy, purge, trash, drop, revoke,
  reset, wipe, send, share, publish, deploy, merge, exec, run, login, logout, auth, apply, and a few
  of the same kind), a word that mentions a secret, token, key, credential or password, an upload or
  write-to-a-file flag (`--upload`, `--output`, `-o`, `--file`, `-f` and kin), a word that points
  at a file or an address (`@file`, `~`, `/path`, `://`), every other program (shells,
  interpreters and runners, `sudo`, delete and move tools, installs, network tools, host control,
  anything that shows logins or keys, `git` and `gh`, a program given as a path), and a background
  job. Like a workspace allow it still holds once the chat read outside text, because only the
  owner's own answer creates it.
- **Push tripwire.** Once a chat has run one of those cloud reads, or a command covered by one of
  those allows, `git push` of an `hq/` branch in that chat no longer runs unasked: it asks like any
  other push, and the card says why. The mark is a row in `owner_push_tripwire`, keyed by the chat
  scope like the allows, and it lapses eight hours after the last cloud use (the owner has one long chat, so a lasting mark would never clear); the session also
  keeps a flag, so a mark that could not be stored still holds for the rest of the turn. The check
  runs before a chat allow of `git push` and before the work-folder rule, so neither reaches
  around it. `sh -c` is sensitive and asks anyway; a helper's own push is a different route
  (`docs/security/PUBLISH.md`).

## The outbound check on an unasked push

An `hq/` push in a work folder is the one workspace command that carries something out, so it runs
with no card only when the one outbound check is clean (`crates/hq-tools/src/host_run/outbound.rs`,
over `hq_core::publish_check`, the same check a helper's publish uses; `docs/security/PUBLISH.md`).
Governance runs it on the computer before it lets the push through, and the tool runs it again right
before the push for a call that went through unasked (`_hq_native_host_run_scanned`, bound to the
arguments), so a commit added in between is read too.

**What runs is what was checked.** A clean check yields the commit and the validated address, and the
tool pushes `<sha>:refs/heads/<branch>` to that address, not the words the model wrote, from a
throwaway bare repository that borrows the work repository's objects, so the work folder's own
configuration is not read by the push (`docs/security/PUBLISH.md`). The push uses
`-c core.hooksPath=/dev/null -c core.fsmonitor=false -c protocol.ext.allow=never -c
push.gpgSign=false -c push.followTags=false -c push.recurseSubmodules=no`, `--no-replace-objects`,
`--no-verify`, `--no-follow-tags` and `--no-recurse-submodules`. A push a card approved runs as the
owner saw it.

The push asks, with the reason on the card, when any of these hold:

- the remote is not `origin` (the unasked shape is `git push [-u] origin hq/<name>` only), or there
  is not exactly one `remote.origin.url`, or it is not a plain `github.com` address, or
  `agent_host.publish.repos` is set and does not list it;
- **the repository's own settings** (local or worktree scope) hold any key outside a short list of
  what a clone, a branch with an upstream, a per-repository commit identity, Git LFS and a linked
  worktree write: `core.repositoryformatversion`, `filemode`, `bare`, `logallrefupdates`,
  `ignorecase`, `precomposeunicode`, `core.hooksPath` (the push runs with hooks off), `user.name`
  and `user.email` (scanned with the commits), `lfs.repositoryformatversion`,
  `extensions.worktreeConfig`, `remote.origin.url`, `fetch` and `gh-resolved` (written by `gh repo set-default`), and
  `branch.<name>.remote|merge|vscode-merge-base`. `core.sshCommand`, `credential.*`, `remote.*.push`,
  proxies, `sslVerify`, `submodule.*`, signing and `include` are not on it. Settings in the owner's
  global or system files are the owner's and do not ask;
- there is an executable `pre-push` hook, in the default hooks folder or wherever `core.hooksPath`
  (any scope) points (this project's own hook is known by its content, and HQ makes its check for
  private words and mailboxes instead, see `docs/security/PUBLISH.md`), an `info/grafts` or `shallow` file, a shallow repository or
  a `refs/replace` ref, because git would then send something other than what was read;
- the branch is missing, or more than 100 commits would go;
- a commit changes a CI, hook or git control file;
- a commit's author or committer name or email, an extra header (the raw commit is read), its
  message or a change holds a credential shape (the existing patterns, plus the secrets in
  HQ's environment), or any output carries a mark where the host blanked or cut text
  (`publish_check::has_host_marker`: `[REDACTED]`, `[... cut`, `[truncated]` and the like), or a
  change is a binary patch, or the output was cut, or any git call failed or timed out.

The commits read are those the destination does not already have, taken from `git ls-remote --heads`
of the validated address (never the local remote-tracking refs, which a repository can set to
anything; more than 300 branches, or an address that cannot be reached, asks). Every read runs with
`--no-replace-objects`.

After a push that went, the tool records `refs/remotes/origin/<branch>` at the pushed commit and,
for `-u`, `branch.<branch>.remote` and `.merge`, because a push to the address does not move them
and `git status` and `gh pr create` need them. Reads also run with `core.commitGraph=false`. The
window between the last read and git starting is closed by the scratch repository
(`docs/security/PUBLISH.md`, "The window that was closed").

Strict choices where the design was open: an unreadable diff asks (it never runs); a binary file asks
(HQ cannot read it); a match on a line a commit removed also asks; the check reads every commit the
push adds, merge commits included. The check never writes and sends nothing anywhere except the
read of the destination's branch list. An owner's yes on a card still runs the push as shown.
Resumed turns keep the normal command rules (owner decision, 2026-12-12); their unasked push goes
through this check like any other.

`hq_core::publish_check::DestinationBinding` (project, remote repository, branch pattern) is the
type later job cards and rules fill in. It has no `Deserialize`, no setter and private fields, and no
tool takes one as an argument, so no model can write one. Today it is built from the repository's own
`origin`, so the destination test checks shape and the owner's list, not an independent identity;
a job card will supply the project and branch from the owner's own words. A binding never covers a
protected branch. Nothing is stored per chat, so there is nothing to lapse.

## Rules learned from approvals

After the owner approves the same `git push origin <branch>` to the same repository three times, the
card offers "Always allow pushing <repository>:<branch>". The rule covers exactly that project,
shape and destination, is made only by the owner's answer, and is listed, expiring and revocable.
Nothing else is offered one. `docs/security/APPROVAL_RULES.md`.

## One card for several calls (`run_steps`)

Asking once per call keeps the owner on the phone. `run_steps` takes 2 to 8 calls in a fixed
order and puts them on one card, in HQ's own chat and for an outside agent on the connector.
HQ's own chat also does this by itself when a model makes several changing calls in one reply.

What does not change:

- Every call goes through the same gate as when it is made alone: refusals, path and injection
  rules, folder allows, charters, walk-away and learned rules.
- The card lists each call with its arguments. The approval is bound to that exact list
  (`args_digest`), is signed and is spent once. Changing, adding or reordering a call asks again.
- Arguments are fixed before the first call runs, so outside text read by an earlier call cannot
  change a later one.

What keeps its own card (`hq_tools::run_steps::batchable`):

- A call that deletes or overwrites (`hq_core::losing`), and a helper started outside its sandbox.
- Merges, HQ changing its own settings or code, task deletes, bulk archives, messages sent in the
  owner's name, device actions, secrets, and any call whose card shows stored text.
- A call the gate has a warning of its own about: the outbound check on a push, a push after a
  cloud read, or a rule that would have refused it.
- Anything not on the list. A new entry is a security decision.

How it runs:

- HQ's own chat (`hq-agent/src/governance/batch.rs`): the calls run in order. The first one that
  would raise a card raises it for itself and the listed calls after it, so calls that need no
  answer run without waiting. If the card is not answered in time, none of the listed calls runs,
  and the resume turn calls `run_steps` with exactly that list. A `run_steps` stops at the first
  call that is refused or says it failed.
- The connector (`hq-web/src/oauth/guard/batch.rs`, `hq-mcp/src/run_steps.rs`): the card is raised
  before anything runs. A list with a call that must be asked alone is refused without asking the
  owner. Each call then runs as its own `hq_call` would, stopping at the first failure.

Turns HQ starts with nobody in the chat do not batch yet.

## Approve all (low risk)

When two or more plain approvals wait and each is tier R0 or R1, the Inbox offers "Approve all N
(low risk)" with the list a tap away. The server decides what may be batched: the `batch` flag
in `notice_words` is true only for an approval of a tool in the R0 or R1 lists that does not lose
anything, has nothing to read first and came before any outside text. `POST
/api/notifications/approve-low-risk` takes up to 25 ids, reads every one again, skips any that is
not a waiting approval or no longer qualifies (it stays waiting), and answers each of the others
through the ordinary approve action, so the exact call a card quotes, the signature and the
counted approval toward a rule are the single card's own. R2 and R3 never batch. Code:
`crates/hq-web/src/batch_approve.rs`.

## How an approval is bound

- The request is a value item whose dedup key is `owner-approval:<chat>:<tool>:<digest>`. The chat
  comes from the runtime (`web:<thread>`, `relay:<platform>:<chat>`), never from the model. The
  digest is SHA-256 of the arguments with keys sorted and the runtime's `_hq_*` keys left out
  (`hq_core::approval_key::args_digest`, shared with the connector).
- A call that acts on stored text its arguments do not carry is bound to that text too
  (`hq_tools::approval_note::stored_text` and `bound_digest`). Today that is
  `work_intake` with no `prompt` of its own, which types the task's title, description
  and acceptance criteria into the agent: the request quotes that prompt as it stands, its hash is
  folded into the digest, and the text is read again just before the call runs. If the task was
  edited after the owner approved, nothing runs and the next call asks about the new text. The
  connector's gate does the same.
- The owner's approval is signed with the install's approval key over the item id and the dedup
  key, so a database write cannot move it to another call.
- An approval lets exactly one call through and lasts 24 hours. A decline lasts as long and is
  reported to the model, which is told not to retry the same call.
- An answer names exactly one request. The web inbox and the phone answer by the item's full id
  (`hq_db::value_items::answer_by_id`), and an approval there is signed whether or not the item had
  been delivered yet. A request already answered, expired or spent answers 409 and is left as it
  was, so approving again never re-arms a spent approval. The short refs a chat button or
  `hq queue approve` take are prefixes, and one that matches more than one waiting request is
  refused instead of approving them all.
- The call waits up to 60 seconds in the turn. If the owner has not answered by then, the call is
  parked (see "A question never stops the job" below) and the model is told to carry on with work
  that does not depend on it. A chat that cannot be resumed (Telegram, Discord) keeps the older
  words: the call is waiting, make exactly the same call again once it is approved.
- One chat may have at most 5 requests waiting (those from the last 3 hours). At the cap, a new request retires the oldest waiting one when that one is over 10 minutes old (`STALE_CARD_MINUTES`): the model has moved on to other words and the owner finds the newest five. A tight loop, every card minutes old, still gets the refusal that names the cap. Arguments too long to review in a message are refused.
- The claude.ai connector's own approval check (`crates/hq-web/src/oauth/guard.rs`) keeps the same
  rule per connection: 5 waiting from the last 3 hours, and at the cap a card over 10 minutes old
  makes way for the new one instead of the connection being refused.
- A store that cannot be read stops the call.
- The call itself (the tool and its arguments without the `_hq_*` keys) is kept beside the item
  (`owner_approvals`), so every app quotes it verbatim. Whether it loses something, and the verb
  the red "Allow {verb}" names, comes from the tool and its arguments through
  `hq_core::losing::tool_verb` (a tool or action named delete, remove, stop and the like; for
  `bash`, the commands it runs, `sudo` and `sh -c` included), never from the model's words.
- Clearing all updates never touches a request, and Undo never brings back a declined one.

## A question never stops the job

A call still unanswered after the 60 second wait is **parked**: a row in `parked_calls`
(`hq_db::parked_calls`, `sql/206_parked_calls.sql`) holds the call as the card showed it (no `_hq_*`
keys), whether the chat had read outside text, and the 24 hour expiry. The model is told the call is
parked, not to repeat it or look for a way around it, and to carry on with everything that does not
depend on it (`governance::parked`). Only web chats park; the row is written by the governance layer
and nothing a model can call reads or writes it, except that closing a card (above) retires its row.

`crates/hq-web/src/owner_resume.rs` looks at the parked calls every few seconds:

- **Approved:** it starts a turn in that chat (`start_driver_turn`, the way routines and sub-agent
  follow-ups start theirs). Several answers in one chat start one turn. The prompt is HQ's, lists the
  approved calls with their exact arguments and says it gives no new permission. The model has to make
  the call again, so the same signed approval is spent by the same gate: exactly once, with exactly
  those arguments, and any other call needs its own approval.
- **Declined:** the same turn tells the model which calls the owner refused, not to retry them or look
  for another way, and to say what did not run.
- **Expired** (24 hours without an answer): HQ posts a line in the chat naming the tool (never its
  arguments) and nothing runs. A request a newer one replaced, or whose approval the model's own
  second call already spent, ends quietly.
- **Busy chat:** the call is handed back and tried again on the next pass.

The resumed turn is a third kind, `RESUME_MODE` (`owner_answer_resume`), neither the owner typing nor
the unattended kind. It has an owner to ask, so the chat's command rules apply as they do to the
owner's own turn. Nobody typed it, so every rule that says "nothing from a turn nobody typed" applies
too: they read `TaintTracker::is_not_typed` (unattended, or resumed by an answer), never
`is_unattended` alone.

| | Owner typed | Unattended (watch, follow-up, driver) | Resumed by an answer |
|---|---|---|---|
| Asks the owner, parks when unanswered | yes | no wait: the call goes on a parked card (web chats, `park_raiser`); runs no `host_run` | yes |
| Command rules (folder and command allows, unasked reads, taint) | per the chat | no allows, no unasked `host_run` | per the chat, nothing added |
| Tools that change HQ itself (`Provenance`) | listed | withheld (`Automated`) | withheld (`Automated`), except the tools of the calls the owner approved (`resume_allows`) |
| HQ's identity note, filing into topics (`identity_refusal`, `topic_refusal`) | clean chat only | refused | refused |
| Starting or retrying a coding job, writing its brief, its budget (`coder_unattended_start`, `not_typed_refusal`) | allowed | refused | refused |
| Prompt counts as the owner's words | yes | no | no |

So a resumed turn gets no permission the chat did not already have. A new asking call parks like any
other; after outside text the usual stops apply.

Checks when a parked call runs: the stored text it acts on is read again (`unchanged`, as for any
call); and a call parked while the chat was clean does not run once the chat has read outside text
since: nothing runs, the approval is spent, and the model is told to ask again with that in view
(`parked::recheck`). The check lasts exactly as long as the approval can be spent: it applies to the
row of the request that is current until that request expires, whatever the row's status (resumed,
retired, still parked), and once. A row belongs to one request (`item_id`): the same call asked
again later is a new request and is not judged by the older row.

**One long chat.** The owner has one main chat (`hq_db::chat::main_thread`), so "per chat" limits
cover everything that job and every later one ask. A parked call is therefore outside the cap of five
waiting cards (`count_waiting_since_with_prefix` does not count it) and its card is never the one
retired for being over ten minutes old (`retire_oldest_waiting_since_with_prefix` skips it), so a job
may leave many questions open and still ask the next one. What bounds a flood instead is
`MAX_PARKED_PER_CHAT` (15), kept before the card exists: `parked::reserve` takes the chat's slot in the
same statement that counts (a `reserved` row, which becomes the parked row when the wait ends and is
given back if the owner answers inside it), so calls asking at once cannot
all pass, and `parked_calls::park` enforces the same bound. A store that cannot be read refuses the
new card and refuses an approved parked call (fail closed). A chat
that has 15 calls parked gets no new card, and the model is told to carry on with other work. Asking
again for a call that is already parked is not a new request and is never refused. Parking itself
reports failure (an error when no parked row was written), and a request that was cancelled or
settled is never parked again by a turn that was still waiting on it. A parked call lasts at most 24 hours, like its card. Nothing parked
outlives its use: a row ends when it is answered, spent, expired or cancelled, and ended rows are
deleted after seven days; the run-time check on a parked call applies once (the approval is spent
either way) and never to a later ask of the same call.

**Stop everything** cancels every parked call, voids every approval the owner gave that no call has
spent yet (`value_items::revoke_unspent_approvals`; the request then reads as declined), and only then
declines the waiting requests. The sweeper's start asks "still wanted?" under the chat's turn lock
(`start_driver_turn_if`), so a press between the sweeper's last look and the start starts nothing and
says nothing. A turn that was still waiting when Stop was pressed cannot park its call afterwards.

**Rows are never left holding.** A pass that dies while it holds a row (HQ restarted during the
start) leaves it `resuming`; a row held for more than two minutes is given back
(`parked_calls::recover_stale`), and every early exit of a pass releases what it held. A reply that dies
while it is asking (Stop, Send now, HQ restarted) leaves its row `reserved`: it is parked if the card
still waits, so the owner's answer starts a turn, and swept if there is no card. That happens at once on
Stop and Send now (`recover_ended_turn`) and when HQ starts (`owner_resume::adopt_orphans`).

**The owner is told, in the chat, when an answer does not start a turn:** the chat was archived, or
refuses a turn HQ starts. The message names the tool and what the owner answered, never the
arguments. An expiry says "without an answer" only when there was none; an approval that lapsed before
the call ran says so. Nothing is posted into a chat with a reply running: the row waits and the next
pass says it.

Not built yet: one card for several waiting requests, a repeat push, and the same for Telegram and
Discord chats (`docs/plans/unattended-work.md`, W1).

A relay turn whose `vault.db` cannot be opened has no inbox to ask through, so a call that needs the
owner is refused with that reason (`OwnerApproval::unreachable`).

## Not covered yet

- `hq chat` in a terminal: an inbox approval for your own terminal is awkward, so a terminal prompt
  is the better design. Tracked in `TECHDEBT.md`.

## Fields on an approval item (for the apps)

`GET /api/notifications` puts these on `metadata.approval`, all set by the runtime from the call:

- `loses` and `verb`: from `hq_core::losing::tool_verb`.
- `consequence`: one plain sentence (`hq_core::losing::consequence`). It follows the tool's name
  (a fixed table: `vault_delete` says the note goes to the Trash and can be restored for 30 days,
  `task_delete` says it cannot be undone), the host the runtime parsed from a fetch ("HQ will open
  example.com and read the page."), or the verb found in a shell command HQ is asked to run. It
  never follows an `action` or inner `tool` argument the model supplied, and it is absent when HQ
  cannot say it truly (the card then shows the request itself).
- `site`: the host of a `web_fetch` call.
- `site_approvals`: how many times the owner answered "Allow once" for that site, across chats
  (`hq_db::fetch_sites::allowed_once_for_host`, table `site_allowed_once`). Only inbox answers
  write it, so a helper session's prompts never count; "Allow all" and a decline never change it.
  It is display only: the apps offer "Allow all for this site" once it reaches two, but the
  server accepts `approve_site` at any count.
- `summary`: for `host_run` (computer, folder, the whole command as `shown_command` quotes it, and
  whether it runs in the background) and `config_edit` (the setting and its new value), a list of
  `{label, value}` rows built by `hq_tools::approval_note::summary` from the bound arguments only,
  never from words a model wrote, and never cut. Absent for every other tool and from an older HQ.
- `tainted`: the chat had read outside text when it asked (`owner_approvals.tainted`).

How the apps answer from a card in a chat or the Inbox: the card shows Decline and Allow when it
shows the decided call in full, which is either the `summary` rows or a description short enough
to read whole; Details opens the whole request (HQ's words and the exact arguments). The phone keeps
a long request whose chat was `tainted` Details-first, so the warning in its words is read before
Allow; the web card shows those words under the summary. An answer is the same
`POST /api/notifications/{id}/action` as the Inbox, bound to the same digest: the card adds no
route and no shortcut. The answered card stays in the chat for a moment with "Approved" or
"Denied", and the Needs you count is refreshed from the same response.

## Zones

`governance::owner_approval::zone_of` sorts every tool into a zone:

- **A, never asked:** notes, tasks, research and web reads, and starting, briefing or delegating
  to a helper (`harness_session_spawn`, `work_intake`, `agent_delegate`).
- **B, asked and pushed:** where work leaves HQ or changes the machine: shell and file edits
  (unless a folder allow covers them), git and GitHub, mail and messages, input to another
  agent, deleting tasks, the owner's other accounts.
- **C, asked, rare:** HQ itself: self-update, `config_edit` set, `host_add`, skills and slash
  commands, creating an unattended watch, helper-setup installs.

Only text this turn read counts for a helper start in a chat the owner drives (`docs/security/PROMPT_INJECTION.md`, "What this turn read, and what an earlier turn left"): a chat that only carries an earlier turn's stamp starts helpers, hands off tasks with no card. The rest of this paragraph is what an unattended session, or one with no approval store, gets for any mark.

A helper start in a chat that has read outside text is not asked about but **narrowed**
(`harness_session::narrow`): the strict sandbox (no credentials, the egress allowlist), and a
brief built from the stored task text, so the start needs a `task_id` and no free text from the
chat reaches the helper. The strict sandbox is stored on the session (`session_strict`), so a resume or restart keeps it wherever it is asked from, and a helper it starts inherits it. A resume from a tainted chat is narrowed too, in every permission mode: its prompt is withheld rather than replaced, no task is needed, and an unattended session may not resume at all. A task filed by a narrowed handoff or by a strict delegator is flagged. Unattended sessions still never start helpers. A task written, or whose title or description was edited, by a tainted session is flagged `origin_tainted` (never cleared), and a helper started from it is narrowed even in a clean chat. Pairing this with
`agent_host.sandbox.strict_paths` keeps client folders on a bounded network.
## Audience: what reaches the owner

One function, `hq_db::inbox_prefs::audience`, decides whether an inbox item is for the owner or
for the agents. The default inbox list (`GET /api/notifications`), the badge counts and web push
all obey it, so they cannot disagree.

- `owner`: anything the owner can approve, reject or answer (a proposal or action-needed item,
  whatever its source), anything the runtime marked `owner_only`, and HQ's own items, task cards,
  reminders, tips and upkeep notices.
- `agent`: helper and delegated-run traffic nobody has to answer, such as finished turns, exits
  and fleet digests.

`GET /api/notifications?include_agent=1` lists the `agent` items too, for the Helpers and Tasks
pages. Each item carries its `audience`. Push never sends an `agent` item, even with
`web_push.push_all`.

## Where an approval can be answered (`reach`)

A plain approval (a tool call HQ asked about, or a request from a claude.ai connection) is answerable from
several places: HQ's own card and banner, the phone's notification shade, the lock screen, a watch, the
launcher's Approvals card, the desktop's bar and the desktop's own notice. Each place used to apply its own
rule, and they disagreed. HQ now decides once, in `crates/hq-web/src/approval_reach.rs`, and sends the answer
on the item as `reach`: `places` (one of `allow`, `decline`, `open` for each of `app`, `home`, `shade`, `bar`,
`desktop`, `lock`, `wrist`) and `line`, one plain line that says the whole request. A place draws its buttons
from `reach` and nothing else: `allow` is Decline and Allow once, `decline` is Decline and Open, `open` is Open.

The rule, from facts HQ read itself (tier, what the call loses, outside text behind it, whether its plain rows
say everything, how old it is), never from words a model wrote:

- A place that shows the whole request (the shade, the launcher card and the desk bar, 400, 300 and 300
  characters of the plain line) may allow it, a delete included, unless HQ says it must be read first
  (`read_first`: a request its rows cannot say whole, or a delete after outside text). Then it may only be
  declined there.
- A security change (R3) is decided in HQ's own app, never from the shade, the card or the bar.
- A place that shows only general words (the lock screen, the watch, the desktop's own notice) may allow only
  what HQ calls low risk (R0 or R1) with nothing to read first and no outside text. The lock screen and the
  watch also stop after ten minutes.
- A request from a connection has no tool row, so it is R2: it is allowed only where its whole text fits.
- A Lockbox request has no tool row either. The code that files it words the whole of it in one line from HQ's
  own facts (`approval_requests::file_with_line`; never the asker's reason). Moving a login or key from a
  file and testing a web app signed in may be allowed where that line fits. A permission that lasts (a
  helper's use of a login) and taking a value out of a file (no undo) are only declined there. Never from a
  lock screen, a watch or a general notice.
- Declining is never held back, and Open is always there.

An answer that names its place (`from`: `shade`, `home`, `bar`, `desktop`, `lock`, `wrist`) is checked again on
the server against the item as it stands now, so a stale notice or an edited app cannot allow what HQ would not
have offered (403, "open HQ to allow it"). An answer from HQ's own card names no place and keeps the card's
rules. A request that is not a plain approval (a helper's question, a sandbox grant, a sign-in, a pairing) has
no `reach` and keeps the rules of the screen that shows it. An older HQ sends no `reach`, and each screen then
keeps the rule it had. Tests: `crates/hq-web/src/approval_reach/tests.rs`.

## Stop everything

The owner's one control that takes everything back (`crates/hq-web/src/stop_everything.rs`,
`POST /api/stop-everything`, `hq stop-everything`). One press, in this order: it stops every reply in
progress (`stop_replies`, web server only, once before and once after the rest) and cancels every open
in-process run; revokes every
command allow, folder allow, helper folder grant, sandbox grant and standing rule (for every chat:
there is one long chat, nothing is scoped to one); declines every request still waiting (each tool
call that asked for approval, and a helper's access, folder, command, merge or publish request); ends every
approval to run a helper without its sandbox, which stops that helper; ends every full pass
([Full pass](FULL_PASS.md)); stops every other
running helper; and then ends the background commands (`host_run` with `background`) and the
programs helpers left running (`host_fix/left_running.rs`: only ones whose environment carries a
helper's mark, only this user's, and never HQ itself). There is no list of things to keep. A helper keeps its work and can be resumed, and
anything HQ needs again asks again.

It is not reachable by a model: the route sits behind the web credential, Lite does not serve it,
and `no_tool_or_mcp_route_reaches_stop_everything` fails if `hq-tools`, `hq-mcp` or `hq-agent`
names it. HQ may tell the owner where the button is. One caveat: the chat `bash` tool can run the
`hq` binary like any command, so `hq stop-everything` is reachable from a shell the model drives
when that shell can open the HQ database. It can only reduce what HQ may do, never widen it.

Each step is independent: one that fails (a computer that does not answer) is named in the result
and the rest still run. A helper or a background command that could not be reached is written down
(`helper_stops_owed`, `host_jobs.stop_asked_at`) and the daemon's minute tick tries it until it
goes through, then says so. Terminals, desktop app terminals, browser permissions and leftover
programs there are not tried again (`docs/techdebt/stop-owes-only-helpers-and-runs.md`). The Inbox line it leaves has counts only, never a path or a command. Not
covered on purpose: a computer's own lockdown (`host_lockdown`, which also refuses new starts until
someone unlocks it at that machine; use Stop every helper for that), the claude.ai connector's
grants, and the sites HQ may fetch.
