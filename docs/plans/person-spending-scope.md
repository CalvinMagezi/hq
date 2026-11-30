# WS1 plan: per person spending scope and provisioned model access

> Planning note written against `main` at `9bfef8ef`. Check every path and line before relying on it; nothing here is built unless the code says so.

Repo: `<repo>` (read only for planning). Two PRs, in order:
**PR a** (budget scope for an identity) and **PR b** (provisioning). PR b does not depend on PR a's code, but both land in this order so the two-identity done test can use a provisioned person later.

Read before starting: root `CLAUDE.md` (gates, 1,500 line file cap, one `changelog.d/<slug>.<kind>.md` per user visible change, shortcuts go in `docs/techdebt/<slug>.md`, "Identity is never model-writable"), `crates/hq-core/CLAUDE.md`, `crates/hq-bridge/CLAUDE.md`. There is no `crates/hq-llm/CLAUDE.md` and no `hq-agent`/`hq-db`/`hq-web` rule beyond the root file; `crates/hq-agent/CLAUDE.md`, `crates/hq-db/CLAUDE.md` and `crates/hq-web/CLAUDE.md` exist and must be read by the worker for the files they touch.

## Goal

Someone can run HQ for another person. Each person's AI spend is capped on its own, and the other person never pastes a key: the owner shows a single use pairing code in person, the other person's device scans it, receives provider, key and default model, tests the key, and stores it exactly as first run does today. At the limit the person sees a plain state, and vault and tasks keep working.

Default taken: one provider key per person, with a cap at the provider (docs/SPENDING_LIMITS.md "At the service"). No gateway that issues tokens.

## What exists today (verified)

- `BudgetScope` is `Global | Provider | Model | Origin`, string form `kind:value`, parsed at `crates/hq-core/src/config/budgets.rs:12-43`, displayed `:45-54`, re-exported `crates/hq-core/src/config/mod.rs:54`.
- The gate is asked with `GateRequest { provider, class, model, origin, estimate_usd }` (`crates/hq-llm/src/budget.rs:22-30`). Built in exactly two places: `Instruments::admit_external` (`crates/hq-llm/src/instrument.rs:104`, image gen and embeddings) and `InstrumentedProvider::ask` (`crates/hq-llm/src/instrument.rs:284`, every chat attempt). Test builders: `crates/hq-agent/src/budget_gate.rs:289`, `crates/hq-llm/src/router/budget_tests.rs` (`GateRequest` import at `:10`).
- The only gate implementation is `LedgerBudgetGate` (`crates/hq-agent/src/budget_gate.rs:34`). `covers()` at `:185-192` decides which budgets bind a call; `status()` at `:94` caches per `name|scope|period|limit`; `report_pressure()` at `:124` ignores Model and Origin scopes.
- Who is calling is NOT known to the gate. The only per call context is the task local `SessionContext { session_id, turn_idx, origin }` (`crates/hq-llm/src/outcome_sink.rs:45-51`), read by `current_context()` (`:85`) and written with `with_origin` (`:74`) or `SESSION_CONTEXT.scope`. It is built at `crates/hq-agent/src/session/mod.rs:407` (`session_context()`), `crates/hq-agent/src/session/context.rs:352` (compaction task), `outcome_sink.rs:56` (`unattributed()`), and a test at `crates/hq-agent/src/backend/chain_tests.rs:695`. The backend chain forwards the context clone (`crates/hq-agent/src/backend/chain.rs:218`).
- Spend is recorded by `DbOutcomeSink::record` (`crates/hq-agent/src/outcome_sink.rs:39-65`) into `task_outcomes` through `execute_insert` (`crates/hq-db/src/task_outcomes.rs:96-130`). Spend is read by `scope_clause`/`scope_spend`/`spend_by_hour` (`crates/hq-db/src/usage_ledger.rs:174-230`) and `budget_status` (`:274`). `usage_daily` (sql `078`) exists but no Rust writes it, so there is no pruning to account for.
- The request identity is `RequestIdentity` (`crates/hq-core/src/identity.rs:20-31`) with `acts_for_owner()` (`:72`) and `family_guest: Option<FamilyGuestInfo>` (`:7-16`, `:27`). It reaches a native session as `NativeHqHooks.identity` (`crates/hq-agent/src/native_hq/mod.rs:65`) and is handed to the builder at `:229-230` (`with_identity`, `crates/hq-agent/src/builder.rs:343`); `session_config` is handed over at `native_hq/mod.rs:228`. `SessionConfig` is `crates/hq-agent/src/session/mod.rs:46`, its `Default` at `:100-113`.
- Sub-agent sessions are built at `crates/hq-agent/src/agents/service.rs:755` (`AgentSession::new(provider, governed, child_config)`), tagged `set_parent_run_id` at `:767`. `ledger_origin()` is `session/mod.rs:416-424`.
- The "Spending" API is `GET /api/budgets` (`crates/hq-web/src/budgets_api.rs`); `BudgetStatus` carries `state` (`Ok|Warning|Exceeded`), `period_start`, `resets_at` (`usage_ledger.rs:259-290`). Web client: `apps/hq-web/src/lib/usageApi.ts`.
- A refusal is a typed `BudgetBlocked` (`budget.rs:42-49`); the backend chain treats it as "this backend unavailable" (`crates/hq-agent/src/backend/mod.rs:394-399`) and the router returns it instead of a generic failure (`crates/hq-llm/src/router/strategy.rs:183`).
- Web first run: `crates/hq-web/src/setup_api.rs` (`try_key` `:106`, `first_key_patch` `:131`, `SAVE_LOCK` `:35`, `scrub_key` `:100`, config writes mode 600), providers in `crates/hq-core/src/setup_provider.rs` (`SetupProvider`, `cheap_model`, `set_key`).
- Pairing: `crates/hq-bridge/src/ticket.rs` (`Purpose { Pair, Register }` `:34-40`, `alpn`/`from_alpn` `:42-70`, `Ticket` `:85-98`), single use `Window` (`code.rs:61-110`: `check` sets `spent`, `Verdict::AlreadyUsed`), host `OpenTicket::open(PairingSpec)` (`host.rs:544`), `Registrar::accept(&Joiner) -> Result<Option<serde_json::Value>>` (`host.rs:~75`) whose value is sent to the joiner in `wire::Final.info` (`wire.rs:89-100`) after the person at the host typed the six digits, and arrives as `join::Joined.info` (`join.rs:52-58`). `hq edge` already uses this shape for `Purpose::Register` (`crates/hq-edge/src/invite.rs:136`, `crates/hq-bridge/src/bridge.rs:869`).

## PR a: budget scope for an identity

### Design (shortest that meets done)

1. New scope `person:<id>`. Spend is recorded with the person, the gate is told the person, a budget covers a call only when `req.person == Some(id)`.
2. The person is set only by the runtime from `RequestIdentity`, carried in `SessionContext`, never from a tool or model argument. The owner has `person = None`, so owner calls are never counted under a person budget and `Global` still covers everyone (stock behaviour is unchanged when no `person:` budget exists).

### New types and signatures

- `hq-core` `crates/hq-core/src/config/budgets.rs`
  - `BudgetScope::Person(String)`; `FromStr` accepts `person:<id>` (value is everything after the first colon, so `person:guest:ana` works), `Display` writes `person:{v}`; update the error text at `:34`; round trip test list at `:208-213`.
  - `BudgetsConfig::problems()` / `enforceable()` unchanged (they do not look at scope).
- `hq-core` `crates/hq-core/src/identity.rs`
  - `impl RequestIdentity { pub fn budget_person(&self) -> Option<String> }`: `family_guest` => `Some(format!("guest:{}", name))`; else `(!self.acts_for_owner()).then(|| self.user_id.clone())`; owner (and `local()`, web owner) => `None`. Doc comment: "Only the runtime sets this; never read from a tool argument".
- `hq-llm`
  - `SessionContext` (`outcome_sink.rs:45`) gains `pub person: Option<Arc<str>>` (default `None` in `unattributed()`); `with_origin` keeps it (it clones the current context, `:74-78`, so no change).
  - `OutcomeEvent` (`outcome_sink.rs:105`) gains `pub person: Option<String>`; `emit_outcome` (`instrument.rs:~194`) sets it from `ctx.person`.
  - `GateRequest<'a>` (`budget.rs:22`) gains `pub person: Option<&'a str>`. Both builders (`instrument.rs:104` and `:284`) fill it from `current_context().person` (clone into a local so the borrow outlives the call). `ExternalCall` needs no new field.
  - `BudgetBlocked` (`budget.rs:44`) gains `pub scope: String` (the budget's scope in string form) so the app can say "your limit" instead of "the limit".
- `hq-db`
  - New `crates/hq-db/sql/165_ledger_person.sql`: `ALTER TABLE task_outcomes ADD COLUMN person TEXT;` plus `CREATE INDEX IF NOT EXISTS idx_outcomes_person ON task_outcomes(person, recorded_at);`. (Migrations are discovered by file name order, `crates/hq-db/src/migrations.rs:251`; latest today is `164_chat_private.sql`.) Check `crates/hq-db/sql/README.md` for naming.
  - `TaskOutcome` (`task_outcomes.rs:11-41`) gains `pub person: Option<String>`; `execute_insert` (`:96-130`) adds `person` as `?23`; update every `TaskOutcome { .. }` literal (`rg "TaskOutcome \{"`; `TaskOutcome::now` sets `None`).
  - `scope_clause` (`usage_ledger.rs:174`) adds `BudgetScope::Person(v) => ("AND person = ?3", Some(v))`. Global stays `origin != 'harness'` with no person filter.
- `hq-agent`
  - `SessionConfig` (`session/mod.rs:46`) gains `pub person: Option<Arc<str>>` (default `None` at `:100-113`). `session_context()` (`:406`) and the compaction scope (`context.rs:352`, copy `self.config.person.clone()` before the `tokio::spawn`) pass it.
  - Set it from the identity at the single join point `native_hq/mod.rs:228-231`: when `hooks.identity` is `Some`, set `session_config.person = identity.budget_person().map(Into::into)` before `.session_config(..)`.
  - Sub-agents inherit: add `person` to the child config at `agents/service.rs:755` from the parent session config (find where `child_config` is derived from the parent config in `AgentService`; if the parent config is not available there, carry it in `RunCtx`, `service.rs:129`). A sub-agent that dropped the person would bypass the cap; this is covered by a named test.
  - `DbOutcomeSink::record` (`outcome_sink.rs:44`) copies `event.person`.
  - `covers()` (`budget_gate.rs:185`): `BudgetScope::Person(p) => req.person == Some(p.as_str())`. `report_pressure` (`:128`) returns early for `Person` like Model/Origin (a person's pressure must not slow other people's routing).
  - `BudgetBlocked` construction in `blocked()` (`:194`) sets `scope: budget.scope.to_string()`; message for a person scope reads "Your spending limit is reached ... resets at <time>" (plain words; see below).
- Plain state for the app (no new endpoint): `GET /api/budgets` already returns `state: exceeded`, `resets_at` and `scope` for each budget (`budgets_api.rs`, `usage_ledger.rs:259`). Add an optional query `?person=<id>` to `budgets_handler` that filters statuses to `scope == person:<id>` plus `global`, so a person's app shows only its own. Web lane: label `person:<id>` in the Spending page and chip (`apps/hq-web/src/lib/usageApi.ts` and the Spending route; find with `rg -l "api/budgets" apps/hq-web/src`, strings via the strings generator rule in root `CLAUDE.md`). Android lane: show the same label in the budgets list in `apps/android/app/src/main/kotlin/example/hq/spike/ui/settings/SettingsViewModel.kt` / `SettingsScreens.kt` (verify names on implementation). Changing limits stays in the web app, as today.
- At the limit vault and tasks keep working: nothing in this change touches them (they do not call the gate; docs/SPENDING_LIMITS.md says so). Keep it true; test below.

### Files and lanes

Rust lane (must compile: `hq-core`, `hq-db`, `hq-llm`, `hq-agent`, `hq-web`; `hq-tools`, `hq-cli`, `hq-daemon`, `hq-relay`, `hq-mcp` compile because they construct `SessionConfig`/`TaskOutcome`/`GateRequest`, so `cargo check` of the workspace, but no builds beyond `cargo check -p` / `nextest -p` listed below):
`crates/hq-core/src/config/budgets.rs`, `crates/hq-core/src/identity.rs`, `crates/hq-llm/src/{budget.rs,instrument.rs,outcome_sink.rs,router/budget_tests.rs}`, `crates/hq-db/sql/165_ledger_person.sql`, `crates/hq-db/src/{task_outcomes.rs,usage_ledger.rs}`, `crates/hq-agent/src/{budget_gate.rs,outcome_sink.rs,session/mod.rs,session/context.rs,native_hq/mod.rs,agents/service.rs,backend/chain_tests.rs}`, `crates/hq-web/src/budgets_api.rs`, docs `docs/SPENDING_LIMITS.md` (add a "Each person" section; bump `updated`), `changelog.d/person-budgets.added.md`.
Web/Android lane: only the label and filter work above. Disjoint from the Rust lane.

### Tests (named; "done when")

- `hq-agent` `budget_gate.rs`: **`two_people_on_one_install_only_the_one_over_its_limit_is_refused`**: budgets `person:ana` and `person:ben` (limit 1, block); ledger holds $2 for `ana` and $0.10 for `ben`; `admit` with `person: Some("ana")` is `Deny` with `scope == "person:ana"`, with `Some("ben")` is `Allow`.
- `budget_gate.rs`: `an_owner_call_with_no_person_is_not_bound_by_a_person_budget`; `global_budget_still_counts_every_persons_spend`; `a_person_budget_reports_no_router_pressure`.
- `hq-core` `budgets.rs`: `person_scope_round_trips` (`person:guest:ana` included, `person:` rejected). `identity.rs`: `budget_person_is_none_for_the_owner_and_set_for_guests`.
- `hq-db` `usage_ledger.rs`: `person_spend_is_measured_per_person`; `task_outcomes.rs` insert/read back includes `person`; migration test that `165` applies on a vault at `164`.
- `hq-llm` (`router/budget_tests.rs` or `instrument.rs` tests): `the_gate_is_told_the_person_from_the_session_context` (scope with `SESSION_CONTEXT`, a recording gate sees `person`), and `an_external_call_carries_the_person` for `admit_external`.
- `hq-agent`: `a_subagent_bills_its_parents_person` (child outcome row has the parent's `person`); `a_model_sent_person_argument_never_changes_the_person` (a tool call with `person` and `_hq_person` args is stripped/ignored; `routing.rs:238` strips `_hq_*`; assert the recorded row's `person` is the runtime's).
- Stock unchanged: `no_person_budget_means_no_behaviour_change` (existing tests in `budget_gate.rs` keep passing untouched; add one with `person: None` everywhere).
- Plain state: `hq-web` `budgets_api` test: with ana over limit, `GET /api/budgets?person=ana` returns `state: exceeded` and a `resets_at`; vault note read/write and a task create via the same router still return 200 (nothing consults the gate).

### Build footprint (PR a)

`cargo check --workspace` (type check only), then `cargo nextest run -p hq-core -p hq-db -p hq-llm -p hq-agent -p hq-web`. Full `clippy`/`nextest --workspace` are the CI gates, run by the worker only if disk allows (no cargo/gradle in this planning session). Web: `cd apps/hq-web && bun run build` only if the web lane changes. Android: the label change is compile checked in CI only.

## PR b: provisioning

### Design (shortest)

Reuse the pairing protocol with a third purpose instead of building a new transport. The owner's HQ is the host showing a QR; the other person's HQ (or the phone app) is the joiner. After the owner types the six digits and accepts, the host's registrar returns the setup payload in `Final.info`, which the joiner receives as `Joined.info`. The single use code, expiry, attempt cap and digit check are the existing `Window` and SAS, so nothing new is invented for "dead after one use".

### New types and signatures

- `hq-bridge` `ticket.rs`: `Purpose::Provision` with `word() = "provision"`; add it to the array in `from_alpn` (`:65`) and the ALPN tests (`:422`, `:430`). `bridge.rs:869` already guards `register` by purpose; add the same guard for the new join function so a Provision ticket cannot finish a Pair or Register and the other way round (purpose is part of the ALPN, `ticket.rs:42`).
- `hq-bridge` new `crates/hq-bridge/src/provision.rs`:
  - `pub struct ProvisionPayload { pub provider: SetupProvider /* string on the wire */, pub api_key: String, pub default_model: Option<String> }` with a manual `Debug` that prints `api_key: "[redacted]"`, and `Serialize`/`Deserialize` into the `info` value. `hq-bridge` must not depend on `hq-core`; carry `provider` as a `String` here and map to `SetupProvider` in the CLI lane (`hq-core/src/setup_provider.rs`).
  - `pub struct ProvisionRegistrar { payload: Mutex<Option<ProvisionPayload>> }` implementing `Registrar::accept`: `take()` the payload (second call returns `Err("already provisioned")`) and return `Ok(Some(serde_json::to_value(payload)?))`.
  - `pub fn parse_payload(info: &serde_json::Value) -> Result<ProvisionPayload>`: rejects unknown provider strings, keys that are empty, longer than 512 chars or contain whitespace (same rule as `clean_key`, `setup_api.rs:65`), and `default_model` longer than 200 chars.
- `hq-bridge` redaction: manual `Debug` for `join::Joined` (`join.rs:51`) and `wire::Final` (`wire.rs:89`) that prints `info` as `Some(<redacted>)`. Today the derived `Debug` would print the key if either is ever logged with `{:?}`; do not rely on nobody doing that.
- `hq-core` or `hq-cli`: the joiner side applies a payload: `verify with try_key` (move `try_key` and `scrub_key` from `crates/hq-web/src/setup_api.rs:100-128` into `hq-core` or call them through a small `pub(crate)` re-export if the CLI already depends on `hq-web`; check `crates/hq-cli/Cargo.toml` and prefer moving to `hq-llm`-level helper to avoid the cycle), then write with the same `first_key_patch` rule (`setup_api.rs:131`) under `SAVE_LOCK` semantics and the same refusal when a key exists (`409` equivalent). Default model: the payload's `default_model` if given, else `SetupProvider::cheap_model()`. Config file mode stays 600.
- `hq-cli` `crates/hq-cli/src/commands/bridge.rs` (1187 lines; do not grow it past the cap, put the new subcommands in a new `crates/hq-cli/src/commands/provision.rs`): `hq provision give --provider <p> --key-from-env VAR [--model <id>]` (host: reads the key from the environment or standard input, never an argument; opens the ticket, prints QR and digit prompt like `hq bridge`), and `hq provision receive <hqpair-link>` (joiner: shows digits, waits, tests, stores). For the phone app, add `provision_receive` to the JSON lines control loop in `crates/hq-cli/src/commands/bridge_control.rs` and a screen under `apps/android/app/src/main/kotlin/example/hq/spike/ui/pairing/` (reuse the QR scan / `hqpair://` door). Link scheme stays `LINK_SCHEME` (`ticket.rs:~12`).
- Docs: `docs/FIRST_RUN.md` section "Provisioned by someone you trust", `docs/PAIRING.md`, `docs/security/PAIRING.md` (new asset A6 "a provisioned key in flight", and a test table row per test below), `changelog.d/provisioned-model-access.added.md`.

### Files and lanes

Rust lane (compile: `hq-bridge` (feature `bridge`), `hq-core`, `hq-cli`, `hq-web` if `try_key`/`first_key_patch` move): `crates/hq-bridge/src/{ticket.rs,provision.rs,join.rs,wire.rs,lib.rs,bridge.rs}`, `crates/hq-core/src/setup_provider.rs` (a `from_str` for the wire string), `crates/hq-web/src/setup_api.rs` (call the moved helpers), `crates/hq-cli/src/commands/{provision.rs,bridge_control.rs,mod.rs}`.
Android lane: `ui/pairing/` new screen and string resources (strings generator, never hand merged `strings_catalogue.xml`). Web lane: none (a person's web app is already served by the existing `/setup` screen; the QR path is CLI and phone only).

### Tests (named)

- `hq-bridge` (two endpoints, like the existing host/join tests): **`a_provision_code_works_once`**: first join with the right digits returns the payload; a second join with the same ticket is refused with `AlreadyUsed` and the registrar is not asked again (`ProvisionRegistrar` `take()` is empty).
- `the_payload_is_sent_only_after_the_digits_are_accepted` (decline or wrong digits: `Joined`/`Final.info` is `None`, registrar not called).
- `a_pair_ticket_cannot_finish_a_provision_and_back` (ALPN mismatch, mirrors `ticket.rs:430`).
- `an_expired_provision_ticket_gives_nothing` (short `ttl` in `Tuning`).
- `the_key_never_appears_in_debug_or_logs`: format `{:?}` of `Joined`, `Final`, `ProvisionPayload`, `Joined` inside `JoinResult`, and capture `tracing` output (tracing test subscriber) during a full provision; assert the key string is absent everywhere. Same for the CLI error path with a provider that refuses: the printed error has the key replaced by `[key]` (`scrub_key`).
- `parse_payload_refuses_junk` (empty key, space in key, 513 chars, unknown provider, huge model id).
- CLI/joiner: `a_bad_key_is_not_stored` (`try_key` fails against a local stub, config untouched); `a_good_key_is_stored_with_mode_600_and_cheap_model` ; `receive_refuses_when_a_key_already_exists`; `the_stock_config_is_unchanged_when_nobody_provisions` (config loads as before, no new required keys).
- Android: unit test for the control-loop message parser only (no instrumented test).

### Build footprint (PR b)

`cargo check -p hq-bridge -p hq-core -p hq-web -p hq-cli`, then `cargo nextest run -p hq-bridge -p hq-core -p hq-cli`, plus `-p hq-web` if `setup_api.rs` changes. Android: CI build only; strings generator output committed per `scripts/resolve-generated.sh` rule.

## Security and privacy boundaries (each is a test above)

1. Identity is never model writable: `person` comes only from `RequestIdentity::budget_person` via `SessionConfig`; `_hq_*` args are stripped (`session/routing.rs:238`), and a test proves a model sent `person` does nothing.
2. The key is never logged, never in `Debug`, never returned by an API, and is scrubbed from provider errors (`scrub_key`). Provision payload is sent only after the person at the host typed the matching six digits.
3. The code is dead after one use, after expiry and after the attempt cap (`Window`), and the host registrar hands the payload out once.
4. The payload is stored only after a one token test succeeds, never replaces an existing key, file mode 600.
5. A person budget never touches another person's calls, nor the owner's, and `Global` still counts all spend.
6. Adoption data rule (root `CLAUDE.md`): the person label is stored only in the local ledger; it is not sent to any provider, relay or push service. Add `person` to nothing that `crates/hq-tools/tests/adoption_stays_local.rs` guards, and confirm that test still passes.

## Risks

- A call that never enters a session scope (daemon background work, `with_origin` sites such as `crates/hq-web/src/auto_title.rs:120`) has `person = None`: it is the owner's, by design. If a person's chat triggers such a call outside the session, it is billed to the owner. Default taken: accept, list as a limit in the doc. Followup file `docs/techdebt/person-unscoped-background-calls.md`.
- `tokio::spawn` does not inherit task locals; the compaction spawn (`context.rs:348-352`) and sub-agents (`service.rs:755`) are the known cases and are handled. Any other spawn that builds `SessionContext` must copy `person`; grep `SessionContext {` after the change.
- Estimate based enforcement overshoots by one call (existing behaviour, `budget_gate.rs:223`); a provider cap is the backstop, which is why the default is a per person provider key with a cap.
- `Global` spend now includes people; an owner who adds a person budget but keeps a small global budget may block the owner first. Doc note.
- Moving `try_key` out of `hq-web` can create a crate cycle; if it does, duplicate nothing: place it in `hq-llm` next to the providers.
- The `info` payload size is bounded by the wire frame limits; keep the payload under the existing frame cap (check `wire.rs` read limit during implementation).

## Open questions (default taken)

1. Person key naming: `guest:<name>` for Discord family guests, `user_id` for other non-owner identities. Default: as written; owners can still add `origin:` budgets.
2. Who shows the QR: the owner's HQ (host). Default: yes, so the key never leaves the owner's machine until accepted.
3. Whether a provisioned person gets their own install or their own identity on the owner's install. Default: both work; PR a covers identities on one install, PR b writes a key into whichever install receives it. Per identity keys on one shared install are not built (see below).
4. Budget limit unit and default values: none shipped; nothing is enforced until configured (existing rule).

## Explicitly not built

- A gateway that issues tokens, or any server side per person key minting.
- Per identity provider keys on one shared install (routing by person to different keys).
- Cloud sync of budgets, admin UI to create people, invoices.
- Editing limits from the phone.
- Counting spend from coding agent harness usage per person.
- Any change when no `person:` budget and no provisioning is used (stock HQ identical).
