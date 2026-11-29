# WS12: support report and rollout controls, implementation plan

> Planning note written against `main` at `9bfef8ef`. Check every path and line before relying on it; nothing here is built unless the code says so.

All paths are relative to the HQ repo root. Every `file:line` was checked against the tree on 2026-11-29, except lines in files that WS2 will create (marked "WS2 plan"). Example names are placeholders. Nothing was built or run for this plan.

## Goal

A person who needs help can show a **support report** made only of counts and version numbers, read exactly what it says, and send it to a helper by their own action. A pack can set the helper's contact (WS2). An owner can roll a release out in stages through the updater. HQ stays as it is when none of this is switched on, and nothing about how the person uses HQ leaves the device.

Owner decision in force: **there is no trial report.** Nothing here measures a trial, counts installs, or phones home. See "Explicitly not built".

## What already exists (verified, so the plan builds on it)

- Phone: Settings, Technical details has a "Copy details" row. It opens a sheet that shows the exact text, with Copy and Not now (`apps/android/app/src/main/kotlin/example/hq/spike/ui/settings/SettingsScreens.kt:1287` opens it, `:1307` `CopyDetailsSheet`). The text is `SettingsWords.copyDetails` (`ui/settings/SettingsWords.kt:620-626`): app version, build, Android version, background state, one HQ word, plus the on-phone "What HQ noticed" counters (`measure/Counters.kt`, `measure/NoticedModel.kt:78-85` `Noticed.block`). Counters are whole numbers, "never sent" (`docs/plans/ux-run/rules-shared.md:296`).
- Web: Settings, Version has `SupportCard` (`apps/hq-web/src/components/settings/BrowserSections.tsx:59`): shows the text, Copy, Not now. Text comes from `supportDetails` (`apps/hq-web/src/lib/supportDetails.ts:10`), which blanks anything shaped like a key.
- Neither app can ask HQ for its own counts, neither can share (only copy), and neither knows a helper.
- Phone updater: `android-channel.json` already carries `rollout` (0 to 100), `withdrawn`, `urgent`, a per-phone bucket drawn once and kept, and "main ignores rollout" (`apps/android/.../update/UpdateLogic.kt:18-26`, `:188`, `:207`; `Updater.kt:467`). `promote.yml:13` has a `rollout` input but applies it only to the Android file (`promote.yml:96-130`); `android-withdraw.yml` withdraws a phone version.
- Server updater (`crates/hq-update`): the signed channel pointer has `seq` and `issued_at` only (`crates/hq-update/src/manifest.rs:83-98`). There is no staged rollout and no withdrawn list. A bad release is handled only by the host-local block (`state.rs:28`, `engine.rs:434-441`) and manual `--pin` / `--rollback`.

So the work is: (1) one counts-only report from HQ, shared from the two existing sheets; (2) the helper contact; (3) bring the server updater to the same rollout vocabulary the phone updater already has.

## Shortest design

### The support report

- A new leaf crate **`hq-support`** owns the report type. It depends on `serde` and `serde_json` only (a boundary test fails if anything else appears, pattern: `crates/hq-finance/tests/boundary.rs`). Its fields are numbers, booleans, small enums and two validated newtypes. There is no `String`, `Vec` or map field, so a free text field cannot be added without a test failing.
- HQ fills it in: `hq_db::support_counts` reads three numbers; the build gives the version; the config gives the edition. `GET /api/support/report` (signed-in apps only) and `hq support report` return the same thing: the typed report, the rendered text, and the helper contact if one is set.
- The apps show **the text** (their own lines plus HQ's lines) in the sheet they already have, with three buttons that are the only way out: Copy, Share (system share sheet, when there is one) and "Message {name}" (only when a valid helper contact exists). Not now closes it and sends nothing. The apps fetch the report only when the sheet opens, never in the background.
- Nothing in Rust sends anything. There is no upload route, no `--send` flag, no outbound call anywhere in the report code.

### Report content (schema 1)

| Key in text and JSON | Type | Source (verified) |
|---|---|---|
| `schema` | 1 | constant |
| `hq` | `Version` | `hq_core::build_info::version()` (`crates/hq-core/src/build_info.rs:27`) |
| `git_sha` | `ShortSha` (7 hex) | `hq_core::build_info::git_sha()` (`:34`), cut to 7 |
| `platform` | enum `linux_x86_64`, `linux_aarch64`, `darwin_aarch64`, `darwin_x86_64`, `windows_x86_64`, `android_aarch64`, `other` | `cfg!` and `std::env::consts` |
| `edition` | enum `full`, `lite`, `mobile` | `HqConfig.profile` (`crates/hq-core/src/config/mod.rs:133-141`) |
| `notes` | u32 | `hq_db::search::indexed_count` (`crates/hq-db/src/search/fts.rs:85`; the same call `vault_status_handler` makes, `crates/hq-web/src/api.rs:54`) |
| `tool_failures_7d` | u32 | `hq_db::tool_failures::call_counts(conn, now - WEEK_SECS, now).1` (`crates/hq-db/src/tool_failures.rs:164`, `WEEK_SECS` at `:9`) |
| `devices_signed_in` | u32 | `hq_db::web_auth::list(db, now).len()` (`crates/hq-db/src/web_auth.rs:194`) |
| `helper` | `none` / `set` / `invalid` | the config (below) |

Text form, one `key value` per line, English, like `Noticed.block`:

```
hq 0.9.3
git_sha 9bfef8e
platform linux_x86_64
edition full
notes 412
tool_failures_7d 3
devices_signed_in 2
helper set
```

Not in the report, by design: any total of calls or messages, active days, capabilities used or never tried, corrections, return visits, offers (all adoption data, `docs/security/ADOPTION_DATA.md`), any message, note title, path, address, key, name, host name, install id, update bucket, pack name, or the helper's name or number.

### The helper contact

Two scalar config keys under one new section, `support.helper_name` and `support.helper_phone`. The owner can set them in `config.yaml`; a pack can set them through WS2's `defaults` allowlist (PR 6, after WS2). Both must be valid or there is no helper (lenient: invalid means none, never an error).

- name: 1 to 40 characters, no control characters, no `://`.
- phone: `+` then 7 to 15 digits, first digit not 0 (`^\+[1-9][0-9]{6,14}$`).

The sheet names the number it will message ("Your helper: {name}, {phone}"), so a pack-set number is never hidden from the person. "Message" opens the phone's own message composer with the shown text filled in; the person still presses send there.

### Rollout controls through the updater

Same vocabulary as the phone's signed file, added to the server's signed channel pointer as optional fields (schema stays 1; a pointer without them behaves exactly as today):

- `rollout`: 0 to 100, the share of hosts offered this release by themselves. Absent means 100. 0 holds everyone.
- `withdrawn`: versions pulled because they have a problem.

A host decides alone, on the host:

- Each host draws one random number 0 to 99 the first time it applies, keeps it in its own `state.json`, and never sends it anywhere. A host is offered the release when its number is below `rollout`.
- A withdrawn target is never installed (skipped, not blocked).
- A host already on a withdrawn version moves to a newer, non-withdrawn release whatever its number.
- `main` channel, `--pin`, `--force` and `--rollback` ignore rollout (as the phone's main channel does).
- No host reports its state. The owner widens a rollout by promoting the same release again with a higher number, as for the phone.

## Done when (named tests)

### The three owner criteria

1. **`adoption_stays_local` is green.** No file it reads changes. Gate: `cargo nextest run -p hq-tools --test adoption_stays_local`. Extra: hq-support test `support_code_never_reads_adoption_data` and `the_report_names_no_adoption_measure` (below), so the two guards cover each other.
2. **Nothing leaves the device without the confirm screen.** Tests under "Confirm screen" below.
3. **The report has no free text fields.** Tests under "No free text" below.

### No free text (Rust, `crates/hq-support`)

- `report::tests::the_report_has_no_free_text_field`: serialize a fully populated report, walk every JSON leaf; each is a number, a bool, a string equal to an enum value, a string matching `^[0-9A-Za-z.+-]{1,40}$` that came from `Version`, or a 7 hex `ShortSha`. Any other string fails.
- `report::tests::the_report_keys_are_exactly_these`: golden list of the keys in the table above. Adding a field means editing this list, which forces review.
- `report::tests::the_report_struct_holds_no_string_or_collection`: reads `report.rs`, takes the text of `pub struct SupportReport { ... }`, fails if it contains `String`, `Vec`, `Map`, `Box` or `Option<String>`.
- `report::tests::a_version_with_text_in_it_is_refused`: `Version::parse` refuses `"0.9.3 hello"`, spaces, `"0.9.3\n"`, `://`, `@`, 41 characters, empty. `ShortSha::parse` refuses 6 or 8 characters and non hex.
- `report::tests::text_lines_are_key_then_value_and_match_the_json`: every line is `key value` with no other characters; each value equals the JSON value.
- `report::tests::the_report_names_no_adoption_measure`: no key contains `used`, `active`, `messages`, `corrections`, `returned`, `first_value`, `offers`, `nudge`, `calls_total`, `bucket`, `pack`.
- hq-web `support_api::tests::the_report_never_holds_a_chat_or_note_word`: seed a vault with a distinctive note title, chat message and device label; the response body contains none of them.
- hq-db `support_counts::tests::counts_failures_in_the_last_seven_days_only`, `counts_are_numbers_only` (the return type has no string).

### Confirm screen (nothing leaves without it)

- Rust, hq-support `tests/stays_put.rs`:
  - `support_code_has_no_way_off_the_device`: reads the production part (text before the first `#[cfg(test)]`) of `crates/hq-support/src/*.rs`, `crates/hq-db/src/support_counts.rs`, `crates/hq-web/src/support_api.rs`, `crates/hq-cli/src/commands/support.rs`, `crates/hq-core/src/config/support.rs`, and fails on any of the same ways out `adoption_stays_local` lists: `reqwest`, `hyper::`, `hq_llm`, `hq_relay`, `hq_memory`, `web_push`, `notify_owner`, `std::net`, `tokio::net`, `Command::new`, `remote_mcp`.
  - `support_code_never_reads_adoption_data`: the same files do not contain `capabilities`, `adoption`, `offers`, `nudge_ledger`, `offer_log`, `AdoptionReport`.
  - `manifest_has_no_path_to_a_model_or_the_network` (`tests/boundary.rs`): `[dependencies]` of `hq-support` is exactly `serde` and `serde_json`.
- Rust, hq-web (`support_api.rs` tests):
  - `support_route_is_read_only`: `/api/support/report` accepts GET only (POST answers 405); there is no other `/api/support/*` route.
  - `support_send_calls_live_only_in_the_confirm_files`: walks `apps/hq-web/src` and `apps/android/app/src/main` (path `../../apps` from `CARGO_MANIFEST_DIR`). Send tokens are `navigator.share`, `navigator.clipboard`, `sms:`, `ACTION_SEND`, `ACTION_SENDTO`, `createChooser`, `setPrimaryClip`. Rules: (a) `lib/supportApi.ts` and `data/HqClient.kt` contain none; (b) `lib/supportSend.ts` is imported only by `components/settings/SupportSheet.tsx`; (c) `SupportShare` (Kotlin) is referenced only from `SettingsScreens.kt` and its own file; (d) any file that mentions `api/support/report` is on the list {supportApi.ts, HqClient.kt}.
- Web, bun tests:
  - `lib/supportFlow.test.ts`: `opening the sheet sends nothing` (fake sender: zero calls), `confirm without opening sends nothing`, `copy sends exactly the shown text once`, `share sends exactly the shown text once`, `message builds an sms link with the shown text and the valid phone`, `not now clears the text and sends nothing`, `an invalid phone offers no message action`, `a second confirm after not now sends nothing`.
  - `lib/supportApi.test.ts`: `the report is read with one GET and nothing else`, `unknown keys are dropped and a bad helper becomes none`.
  - `lib/supportDetails.test.ts` (extend): `counts and a 7 character sha survive blanking`.
  - `components/settings/SupportSheet.test.tsx` (static markup): `the sheet shows the text, the helper name and number, Copy, Share and Not now`, `no helper means no Message button`, `the report is fetched only when the sheet opens`.
- Android, JVM tests:
  - `ui/settings/SupportShareTest.kt`: `nothingIsBuiltBeforeConfirm` (`SupportFlow.send` in Closed returns null), `copyShareAndMessageCarryTheShownText`, `aBadPhoneOffersNoMessage`, `smsUsesOnlyPlusAndDigits`, `notNowClearsTheFlow`, `aSecondConfirmAfterNotNowSendsNothing`.
  - `data/SupportReplyTest.kt`: `parseKeepsTextAndAValidHelperOnly`, `aReplyWithoutTextIsNull`.
  - `measure/CopyDetailsTest.kt` (existing, unchanged) keeps passing: `copyDetails` is not edited.

### Helper contact and stock behaviour (Rust, hq-core)

- `config::support::tests::stock_config_serializes_without_a_support_key`: `serde_json::to_value(HqConfig::default())` has no `support` key and equals today's output (the field uses `skip_serializing_if`).
- `helper_needs_both_a_valid_name_and_a_valid_phone`, `a_phone_must_be_e164` (table: `+256700000000` ok; `0700000000`, `+0123456789`, `+12`, `+1234567890123456`, `+1 234`, `+1234;ls` refused), `a_name_with_a_link_or_control_character_is_refused`, `a_forty_first_character_is_refused`, `the_file_can_set_the_helper`, `edition_maps_each_profile`.
- hq-tools-coding `coding::config::tests::config_manage_refuses_the_support_key` (a model must not set the number the report goes to).
- hq-web `lite_serves_the_support_report` (`lite_allows("/api/support/report")`), `support_route_needs_the_token` (`web_path_is_guarded("/api/support/report")`, `crates/hq-web/src/auth.rs:123-128`).
- hq-web `no_tool_or_mcp_route_reaches_the_support_report`: same scan as `memory_api.rs:535-555`, over `hq-tools/src`, `hq-mcp/src`, `hq-agent/src`, `hq-llm/src`, `hq-memory/src`, `hq-relay/src`, for the names `api/support`, `hq_support`, `support_counts`. So no model, helper, relay or connector can ask for it or be handed it.
- hq-cli `commands::support::tests::report_text_equals_the_route_text`, `report_json_has_the_schema_keys`, `support_is_open_in_lite` (`LiteRule::Open`).
- hq-pack (PR 6, WS2 plan) `defaults_allowlist_includes_the_helper_keys`; hq-core `pack_can_set_the_helper_contact`, `owner_file_beats_the_pack_helper`.

### Rollout (Rust, `crates/hq-update`, and scripts)

- `manifest::tests::rollout_and_withdrawn_are_optional_and_checked`: absent is fine; `rollout` 101 refused; more than 32 `withdrawn` entries refused; an entry that is not a version refused.
- `manifest::tests::a_pointer_without_them_serializes_as_today`: parse then serialize a stock pointer, bytes unchanged.
- `rollout::tests`: `no_terms_always_installs`, `a_bucket_below_the_rollout_installs_and_one_at_or_above_is_held`, `rollout_zero_holds_everyone`, `rollout_100_holds_nobody`, `main_channel_ignores_rollout`, `a_withdrawn_target_is_never_installed`, `a_host_on_a_withdrawn_version_moves_off_it_whatever_its_bucket`, `a_withdrawn_target_is_not_taken_even_when_the_host_is_on_a_withdrawn_version`.
- `state::tests`: `bucket_survives_save_and_load`, `old_state_json_without_a_bucket_loads`.
- `engine_tests`: `a_held_host_skips_and_remembers_the_pointer`, `widening_the_rollout_installs_on_the_next_run`, `the_bucket_is_drawn_once_and_kept`, `a_pin_ignores_rollout`, `force_ignores_rollout`, `a_withdrawn_release_is_skipped_and_not_blocked`, `check_reports_held_without_writing_state`, `a_stock_pointer_behaves_as_before` (the existing 1,689 lines of engine tests pass unedited except for constructor calls), `no_request_carries_the_bucket_or_any_host_fact` (the fake `Http` records every URL; they are exactly the pointer, manifest, signature and artifact URLs, none with a query).
- `scripts/release/selftest.sh` (extend, near `:117`): `channel.sh` without the new flags yields a pointer whose keys are exactly today's; with `--rollout 20 --withdrawn 0.9.2` it adds `rollout` 20 and `withdrawn ["0.9.2"]`; `--rollout 101` and `--withdrawn "bad version"` exit 2.

## Security and privacy boundaries (each one a test above)

| Threat | Rule | Test |
|---|---|---|
| Adoption data leaves the device | The report has no usage field and its code never touches adoption modules | `the_report_names_no_adoption_measure`, `support_code_never_reads_adoption_data`, `adoption_stays_local` |
| Free text or a name sneaks in | Typed fields only; versions and sha are validated newtypes | the "No free text" tests |
| Sent without the person seeing it | Rust code has no way out; apps send only from the sheet's three buttons, with the shown text | `support_code_has_no_way_off_the_device`, `support_send_calls_live_only_in_the_confirm_files`, the flow tests |
| A model or connector reads or is given the report | Route is behind the web token; no tool, MCP, agent, LLM, memory or relay source names it | `support_route_needs_the_token`, `no_tool_or_mcp_route_reaches_the_support_report` |
| A model redirects reports to a number it chose | `support` is owner-only in `config_manage` | `config_manage_refuses_the_support_key` |
| A pack points reports at a stranger | The sheet shows the name and the number; the person still presses Message and then send; the report is counts only | `the sheet shows the text, the helper name and number`, `a_phone_must_be_e164` |
| Link or code in the helper name | No `://`, no control characters, 40 characters | `a_name_with_a_link_or_control_character_is_refused` |
| `sms:` link injection | The number is `+` and digits only; the body is percent encoded | `smsUsesOnlyPlusAndDigits`, `message builds an sms link ...` |
| Keys in the text | `supportDetails` blanks key shapes on the combined text; the report holds no secret to blank | `counts and a 7 character sha survive blanking` |
| Stock config changes | `support` is skipped when empty | `stock_config_serializes_without_a_support_key` |
| Update bucket becomes an identifier | Drawn locally, stored in root-owned state, never in a request or the report | `no_request_carries_the_bucket_or_any_host_fact`, `the_report_names_no_adoption_measure` (no `bucket`) |
| A forged pointer holds or releases hosts | The pointer is already minisign-verified before any field is read; `rollout` and `withdrawn` are inside the signed bytes | existing `fetch_verified` tests, plus `rollout_and_withdrawn_are_optional_and_checked` |
| A withdrawn list strands a host | A withdrawn target is skipped, never blocked; a newer release still installs; `--pin` always works | `a_withdrawn_release_is_skipped_and_not_blocked`, `a_pin_ignores_rollout` |

## New types and signatures

### `crates/hq-support/src/lib.rs` (new leaf crate)

```rust
pub const SCHEMA: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct Version(String);          // ^[0-9A-Za-z.+-]{1,40}$
impl Version { pub fn parse(s: &str) -> Option<Self>; pub fn as_str(&self) -> &str; }

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct ShortSha(String);         // 7 lowercase hex
impl ShortSha { pub fn parse(s: &str) -> Option<Self>; /* takes the first 7 of a longer sha */ pub fn from_long(s: &str) -> Option<Self>; }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Platform { LinuxX8664, LinuxAarch64, DarwinAarch64, DarwinX8664, WindowsX8664, AndroidAarch64, Other }
impl Platform { pub fn current() -> Self; }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Edition { Full, Lite, Mobile }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HelperState { None, Set, Invalid }

/// Counts and version numbers only. Adding a field is a privacy change: update the golden key list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SupportReport {
    pub schema: u32,
    pub hq: Version,
    pub git_sha: ShortSha,
    pub platform: Platform,
    pub edition: Edition,
    pub notes: u32,
    pub tool_failures_7d: u32,
    pub devices_signed_in: u32,
    pub helper: HelperState,
}
impl SupportReport {
    /// One `key value` line each, English, newline terminated.
    pub fn text(&self) -> String;
}
```

### `crates/hq-db/src/support_counts.rs` (new)

```rust
pub struct SupportCounts { pub notes: u32, pub tool_failures_7d: u32, pub devices_signed_in: u32 }
/// Reads three numbers. Saturates at u32::MAX. Reads no text column.
pub fn counts(db: &Database, now: i64) -> anyhow::Result<SupportCounts>;
```

### `crates/hq-core/src/config/support.rs` (new)

```rust
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SupportConfig {
    #[serde(default)] pub helper_name: Option<String>,
    #[serde(default)] pub helper_phone: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Helper { pub name: String, pub phone: String }
impl SupportConfig {
    pub fn is_empty(&self) -> bool;                 // for skip_serializing_if
    pub fn helper(&self) -> Option<Helper>;         // both valid, else None
    pub fn state(&self) -> hq_support::HelperState; // None if both absent, Invalid if present but not valid
}
pub fn valid_helper_name(s: &str) -> bool;
pub fn valid_helper_phone(s: &str) -> bool;
impl HqConfig { pub fn edition(&self) -> hq_support::Edition; }
```

### `crates/hq-web/src/support_api.rs` (new)

```rust
/// GET /api/support/report -> { "report": {...}, "text": "...", "helper": {"name","phone"} | null }
pub(crate) async fn report_handler(State<Arc<WsState>>) -> Result<impl IntoResponse, ApiError>;
```

### `crates/hq-cli/src/commands/support.rs` (new)

```rust
#[derive(Subcommand)]
pub enum SupportAction { /// Print the support report (counts and versions only; sends nothing)
    Report { #[arg(long)] json: bool } }
pub fn run(config: &HqConfig, action: SupportAction) -> anyhow::Result<()>;
```

### `crates/hq-update` additions

```rust
// manifest.rs, in ChannelPointer
#[serde(default, skip_serializing_if = "Option::is_none")] pub rollout: Option<u8>,
#[serde(default, skip_serializing_if = "Vec::is_empty")]   pub withdrawn: Vec<String>,

// rollout.rs (new, keeps engine.rs under the 1,500 line cap)
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Terms { pub rollout: Option<u8>, pub withdrawn: Vec<semver::Version> }
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict { Install, Held { rollout: u8 }, Withdrawn }
pub fn verdict(t: &Terms, target: &Version, current: &Version, channel: &str, bucket: u8) -> Verdict;

// state.rs, in State
#[serde(default)] pub bucket: Option<u8>,
pub fn bucket_or_draw(&mut self, draw: impl FnOnce() -> u8) -> u8;

// ports.rs, in trait Host (default keeps every existing implementor compiling)
fn draw_bucket(&self) -> u8 { 0 }

// engine.rs
// Resolved gains `terms: Terms`; CheckReport gains `held_by_rollout: bool` and `withdrawn: bool`.
```

`Platform`, `Edition` and the key list are fixed in schema 1; a new value is a schema change.

## Exact changes, by PR and lane

Order: PR S first, then PR 1; PRs 2, 5 in parallel with 1; 3 and 4 after 2 and S; 6 after WS2 PR 2.

### PR S (web lane): strings. Builds: bun only.
- `apps/strings/en.yaml`: add beside `copy_details_*` (`:570-575`), each a whole sentence: `support_body` ("This is everything that will be sent: versions and counts. Read it first. Nothing is sent until you press a button."), `support_share` ("Share"), `support_message_helper` ("Message {name}"), `support_helper_line` ("Your helper: {name}, {phone}"), `support_no_answer` ("HQ did not answer, so this shows this app's details only."), `support_no_messaging_app` ("No messaging app is set up on this device. Use Copy instead."), `support_shared` ("Shared.").
- Regenerate `apps/hq-web/src/strings/en.gen.ts` and `apps/android/app/src/main/res/values/strings_catalogue.xml` with `bun scripts/strings/build.ts`; CI runs `--check`. On conflict use `scripts/resolve-generated.sh`.
- Gate: `cd apps/hq-web && bun install && bun run build && bun test`.

### PR 1 (Rust lane): `hq-support` crate. Builds: `hq-support` only.
- `Cargo.toml:3-47`: add `"crates/hq-support"` to `members`; near `:181-184` add `hq-support = { path = "crates/hq-support" }`.
- New `crates/hq-support/{Cargo.toml, CLAUDE.md, src/{lib,report}.rs, tests/{boundary,stays_put}.rs}`. `Cargo.toml` depends on `serde` and `serde_json` only; `tests/stays_put.rs` uses `include_str!` on the files in PR 2 only after PR 2 exists, so in PR 1 it lists them as `std::fs` reads that skip a missing file; PR 2 turns "missing" into a failure.
- `docs/security/SUPPORT_REPORT.md` (what is in it, what is not, who sends it, the guard tests). `docs/security/ADOPTION_DATA.md`: one paragraph under "Where it may not go": the support report is not adoption data, holds none, and shares only by the person's own action.
- `changelog.d/support-report.added.md`.
- Gate: `cargo nextest run -p hq-support`, `cargo clippy -p hq-support --all-targets -- -D warnings`.

### PR 2 (Rust lane): counts, config, route, command. Builds: the workspace (hq-core is the root).
- `crates/hq-db/src/lib.rs:59`: `pub mod support_counts;` (alphabetical, after `subagent_runs`). New `crates/hq-db/src/support_counts.rs`.
- `crates/hq-db/src/tool_failures.rs:164`: `fn call_counts` becomes `pub fn call_counts` (no other change).
- `crates/hq-core/Cargo.toml`: add `hq-support = { workspace = true }`.
- `crates/hq-core/src/config/mod.rs`: `pub mod support;` in the module list (`:1-36`); after `:141` (`pub mobile`) add `#[serde(default, skip_serializing_if = "SupportConfig::is_empty")] pub support: SupportConfig,`; in `Default` (`:517-538`) add `support: SupportConfig::default(),`. New `crates/hq-core/src/config/support.rs`. The hand written `Debug` (`:110`) prints nothing about `support` (a phone number is personal).
- `crates/hq-tools-coding/src/coding/config.rs:12`: `OWNER_ONLY_KEYS = &["github_write", "skills", "support"]`. (WS2 PR 2 edits the same line to add `"pack"`; whoever merges second keeps both.)
- `crates/hq-web/src/support_api.rs` (new); `crates/hq-web/src/lib.rs`: `mod support_api;` beside `mod adoption_api;` (`:9`, alphabetical); `crates/hq-web/src/router.rs:174`: in `settings_routes` add `.route("/api/support/report", get(support_api::report_handler))` after the adoption route; `crates/hq-web/src/profile_gate.rs:18`: add `"/api/support/report"` to `LITE_API`.
- `crates/hq-cli/src/cli.rs:741` area: add `/// Print the support report: versions and counts, never sent` `#[command(subcommand)] Support(SupportAction),` beside `Offers` (`:747-749`); `crates/hq-cli/src/dispatch.rs:426` area: `Commands::Support(action) => commands::support::run(config, action),`; add `Commands::Support(_)` to the `LiteRule::Open` arm (`:95-116`); `crates/hq-cli/src/commands/mod.rs:1`: `pub mod support;`.
- `crates/hq-cli/CLAUDE.md` and `crates/hq-web/CLAUDE.md`: one entry-point row each. The root `CLAUDE.md` is near its 20 KB cap, so no row there.
- `docs/security/SUPPORT_REPORT.md` gains the route and command. `changelog.d/support-report-route.added.md`.
- Gate: `cargo clippy --workspace --all-targets -- -D warnings`, `cargo nextest run --workspace`, `cargo test --workspace --doc`, `cargo nextest run -p hq-tools --test adoption_stays_local`.

### PR 3 (web lane): the sheet. Builds: `apps/hq-web` only. Needs PR S and PR 2's JSON shape.
- `apps/hq-web/src/lib/supportApi.ts` (new): `fetchSupportReport(signal?): Promise<SupportReply | null>`; one GET of `/api/support/report`; `parseSupportReply(json)` keeps `text` (string, at most 2,000 characters) and a helper only if the name and phone pass the same rules.
- `apps/hq-web/src/lib/supportFlow.ts` (new): pure state: `type Flow = { kind: 'closed' } | { kind: 'showing'; text: string; helper: Helper | null }`; `open(text, helper)`, `close()`, `confirm(flow, action: 'copy' | 'share' | 'message', sender): boolean` that calls the sender only when `flow.kind === 'showing'` and passes `flow.text`.
- `apps/hq-web/src/lib/supportSend.ts` (new): `makeSender(env)` with `copy`, `share` (only if `navigator.share` exists), `messageHref(phone, text)` = `sms:` + phone + `?body=` + `encodeURIComponent(text)`. The only file with the send tokens.
- `apps/hq-web/src/components/settings/SupportSheet.tsx` (new): replaces the body of `SupportCard` (`BrowserSections.tsx:59-87`): button opens the flow, fetches the report then, shows `supportDetails([...appLines, reply.text])`, the helper line, then Copy, Share (hidden when unavailable), Message {name} (hidden with no helper), Not now. If the fetch fails, it shows `support_no_answer` and the app's own lines.
- `BrowserSections.tsx:54` and `:59-87`: render `<SupportSheet lines=... />`; remove the inline clipboard call.
- Tests as named above. Gate: `bun run build`, `bun test`, `bun scripts/strings/build.ts --check`.

### PR 4 (Android lane): the sheet. Builds: the Android app only (gradle, run by the implementer). Needs PR S and PR 2.
- `apps/android/app/src/main/kotlin/example/hq/spike/data/HqClient.kt:314` area (the `capabilitySuggestions` pattern): `suspend fun supportReport(): SupportReply?` (null on error), plus `data class SupportReply(val text: String, val helper: Helper?)` and `object SupportReplyParser` (JVM testable, drops a bad helper).
- `ui/settings/SupportShare.kt` (new): `data class Helper(name, phone)`, `sealed interface SendAction { Copy; Share; Message }`, `data class SendSpec(val kind: Kind, val text: String, val phone: String?)`, `class SupportFlow { fun open(text, helper); fun close(); fun send(action): SendSpec? }` (null unless open; the text is the stored one), and `fun SendSpec.toIntent(): Intent` (`ACTION_SEND` chooser as in `NoteMenu.kt:135-136`; `ACTION_SENDTO` with `smsto:` and `sms_body` for Message; `ActivityNotFoundException` is caught and shows `support_no_messaging_app`).
- `ui/settings/SettingsScreens.kt:1258` (`Technical`): when the row is tapped, ask `HqClient.supportReport()` for the report (a coroutine, only on tap), then open the sheet with the existing text plus `\n` plus the reply text (or the existing text alone with the `support_no_answer` line). `:1307` `CopyDetailsSheet` gains `share: SupportFlowHost? = null`; with the default `null` the sheet is exactly today's, so the backup sheet (`SettingsBackup.kt:186`) is unchanged. With a host it adds Share and Message {name} buttons and the helper line.
- `SettingsWords.copyDetails` (`SettingsWords.kt:620`) is not edited.
- Tests as named above. Android lane never touches `en.yaml`.

### PR 5 (Rust lane, plus scripts): rollout. Builds: `hq-update`, then `hq-cli` (it links `hq-update`).
- `crates/hq-update/Cargo.toml`: move `rand = { workspace = true }` from `[dev-dependencies]` to `[dependencies]` (already in the lock file, `Cargo.toml:143` pins 0.8).
- `crates/hq-update/src/manifest.rs:83-98`: the two fields. `:237-266` (`ChannelPointer::parse`): `rollout <= 100`, `withdrawn.len() <= 32`, each entry passes `parse_version` (no `+`).
- `crates/hq-update/src/rollout.rs` (new) and `lib.rs`: `pub mod rollout;` (alphabetical).
- `crates/hq-update/src/state.rs:53-62`: the `bucket` field and `bucket_or_draw`. `State::save` already writes atomically (`:140-151`).
- `crates/hq-update/src/ports.rs` (`Host` trait): `draw_bucket` with a default of `0`. `real.rs:330` (`impl Host for RealHost`): `fn draw_bucket(&self) -> u8 { rand::Rng::gen_range(&mut rand::thread_rng(), 0..100) }`. `testkit.rs:356` (`impl Host for World`): a `bucket: Cell<u8>` field the tests set.
- `crates/hq-update/src/engine.rs`: `Resolved` (`:94`) gains `terms`; in `resolve` (`:185-266`) fill it from the pointer (`Terms::default()` on the pin path). `check` (`:332-384`): compute the verdict with `state.bucket` when present (no draw, no write); set `held_by_rollout` and `withdrawn` on `CheckReport` (`:34`); a held or withdrawn target gives `update_available: false` and a note. `apply` (`:385-): after the downgrade branch (`:419`) and the block check (`:434-441`), and only when `pin.is_none() && !opts.force && !opts.dry_run`, draw the bucket under the lock (`state.bucket_or_draw(|| self.host.draw_bucket())`, saved), call `rollout::verdict`; `Held` and `Withdrawn` call `remember_pointer` and return `Outcome::Skipped { version, reason }` (no new variant, so exit codes and `describe` at `cli.rs:77` stay). In dry run use `state.bucket` if present, else treat as not held.
- `crates/hq-update/src/cli.rs:240-258`: the human check line says "held by a staged rollout" or "withdrawn" when set. JSON gains the two booleans (additive).
- `scripts/release/channel.sh`: optional `--rollout N` and `--withdrawn "v1,v2"` (validated like `seq`); the two keys are written only when given, so default output is byte for byte today's.
- `.github/workflows/promote.yml`: validate `rollout` and a new `withdraw` input (comma separated versions, regex `^[0-9A-Za-z.+,-]*$`) in a step before signing (today the check runs only in the Android step, `:114`, after the stable pointer is signed at `:81`); pass `--rollout "$ROLLOUT"` only when it is below 100 and `--withdrawn` only when given; update the input text at `:13-16` to cover hosts as well as phones. `auto-promote.yml` is unchanged (it passes no rollout, so 100).
- `docs/UPDATE_SYSTEM.md`: "Channel pointers" (add the two fields), "`hq update`" (the check output), "Operations" (staged rollout and withdraw runbook: promote the same tag again with a higher `rollout`; promote the fix with `withdraw` set).
- `crates/hq-cli/CLAUDE.md`: extend the "Pull-based updates" row. `changelog.d/server-rollout.added.md`.
- Gate: `cargo nextest run -p hq-update`, `cargo clippy -p hq-update --all-targets -- -D warnings`, `cargo check -p hq-cli`, `bash scripts/release/selftest.sh`.

### PR 6 (Rust lane): helper contact from a pack. Needs WS2 PR 1 and 2 merged. Builds: `hq-pack`, `hq-core`.
- Stop and wait if `crates/hq-core/src/config/pack.rs` does not exist yet.
- `crates/hq-pack/src/policy.rs` (WS2 plan, `DEFAULT_KEYS`): add `"support.helper_name"` and `"support.helper_phone"`. Neither contains a denied fragment (`token`, `secret`, `key_file`, ...), so the deny list test stays green.
- `crates/hq-core/src/config/pack.rs` (WS2 plan, `defaults_layer`): the "scalar type matches the stock default" rule accepts a string where the stock value is absent (`Option<String>`), for these two keys.
- `docs/PACKS.md` (WS2 plan): add the two keys to the allowlist table, with the validity rules.
- Tests: the three named under "Helper contact".
- A pack value that fails `valid_helper_*` is not an error: `helper()` returns `None` and the report says `helper invalid`.

## File ownership by lane

- **Rust lane** (PRs 1, 2, 5, 6): `Cargo.toml`, `Cargo.lock` (generated), `crates/hq-support/**`, `crates/hq-db/src/{lib.rs, support_counts.rs, tool_failures.rs}`, `crates/hq-core/{Cargo.toml, src/config/mod.rs, src/config/support.rs, src/config/pack.rs}`, `crates/hq-tools-coding/src/coding/config.rs`, `crates/hq-web/src/{lib.rs, router.rs, profile_gate.rs, support_api.rs}`, `crates/hq-cli/src/{cli.rs, dispatch.rs, commands/mod.rs, commands/support.rs}`, `crates/hq-cli/CLAUDE.md`, `crates/hq-web/CLAUDE.md`, `crates/hq-update/**`, `crates/hq-pack/src/policy.rs`, `scripts/release/{channel.sh, selftest.sh}`, `.github/workflows/promote.yml`, `docs/UPDATE_SYSTEM.md`, `docs/security/{SUPPORT_REPORT.md, ADOPTION_DATA.md}`, `docs/PACKS.md`, `changelog.d/*`.
- **Web lane** (PRs S, 3): `apps/strings/en.yaml`, `apps/hq-web/src/strings/en.gen.ts` (generated), `apps/hq-web/src/lib/{supportApi.ts, supportFlow.ts, supportSend.ts, supportDetails.ts, *.test.ts}`, `apps/hq-web/src/components/settings/{SupportSheet.tsx, BrowserSections.tsx, SupportSheet.test.tsx}`.
- **Android lane** (PR 4): `apps/android/app/src/main/kotlin/example/hq/spike/{data/HqClient.kt, ui/settings/SupportShare.kt, ui/settings/SettingsScreens.kt}`, `apps/android/app/src/main/res/values/strings_catalogue.xml` (generated by PR S; Android only reads it), `apps/android/app/src/test/kotlin/example/hq/spike/{ui/settings/SupportShareTest.kt, data/SupportReplyTest.kt}`.
- Web and Android depend only on the `/api/support/report` JSON shape, which PR 2's `support_api` test pins (`{report, text, helper}`).

## Build footprint

| PR | Must compile and test |
|---|---|
| S | `bun` build and tests, no Rust, no gradle |
| 1 | `hq-support` (two dependencies) |
| 2 | `hq-support`, `hq-db`, `hq-core` and everything above it: in practice the whole workspace |
| 3 | `apps/hq-web` (bun) |
| 4 | the Android app (gradle, JVM unit tests) |
| 5 | `hq-update`, then `cargo check -p hq-cli` |
| 6 | `hq-pack`, `hq-core` (and dependents, as WS2 PR 2) |

The new `rand` use in `hq-update` adds no new crate to the lock file. `hq-support` adds one tiny crate.

## Risks

- **Fingerprinting by exact counts.** `notes`, `tool_failures_7d`, `devices_signed_in` are exact. They are shown to the person before anything is sent and go only to the person they pick. Accepted.
- **`tool_failures_7d` comes from `tool_usage`, which the adoption report also reads.** It counts errors, not use, and no total is reported. `docs/security/SUPPORT_REPORT.md` says so; flagged as an open question.
- **Pack-set helper number.** A pack could name a stranger. Mitigated by showing name and number on the sheet and by the report being counts only; the person can press Copy instead.
- **Message length.** The phone's block (about 30 lines) plus the report is over one text message and splits. Share and Copy are the primary paths.
- **Android messaging app missing.** `ActivityNotFoundException` is caught; the sheet tells the person to use Copy.
- **Web `navigator.share` is not everywhere.** Share is hidden when absent; Copy remains.
- **Held hosts look stuck.** `hq update --check` says "held by a staged rollout"; `docs/UPDATE_SYSTEM.md` explains it. The owner has no remote view of rollout progress (by design).
- **Old updaters ignore the new pointer fields.** A host on an older updater installs whatever the pointer names. Documented; there is no way to retrofit it.
- **`rollout` set but `seq` missing.** A pointer with no `seq` cannot be ordered against a replay (existing warning); `promote.yml` always sets `seq`, so the workflow path is safe.
- **Merge conflicts.** `config.rs:12` (with WS2), `en.yaml` and its generated outputs, `Cargo.toml` members. Use `scripts/resolve-generated.sh` for generated files and keep both edits in `config.rs:12`.
- **`engine.rs` size.** It is 1,091 lines; the new logic lives in `rollout.rs` so the 1,500 line cap (`scripts/ci/file-size.py`) is not reached.

## Open questions (default taken)

1. Include `tool_failures_7d`, which is derived from the table adoption also reads? **Default: include; documented as an error count, not a use measure. The owner may drop it by deleting one field and its golden key.**
2. A bad helper value in a pack: refuse to start (as WS2 does for other bad defaults) or ignore? **Default: ignore (no helper, `helper invalid` in the report), because a contact typo should not stop HQ on a phone.**
3. Helper channel: phone number only, or email too? **Default: phone only; both apps have a message composer path. Email is a later key.**
4. Should the report carry update facts (channel, held, withdrawn)? **Default: no. Updater state is root-owned and the report is built by the unprivileged service. A helper runs `hq update --check --json`.**
5. Does rollout apply on the `main` channel? **Default: no, like the phone's main channel.**
6. Should a host on a withdrawn version roll itself back? **Default: no. It only moves forward to a fixed release; `hq update --rollback` stays a human action.**
7. Draw the bucket during `--check`? **Default: no (check may run unprivileged and must not write). It is drawn at the first non-forced `--apply`.**
8. Show the report on the desktop window? **Default: it is the web app, so it gets the web sheet; no desktop work.**
9. A "describe the problem" box? **Default: no. It would be free text.**

## Explicitly not built

- **A trial report of any kind** (owner decision). No adoption numbers, no install counts, no active-day or return-visit export, no opt-in trial switch, no report back from rollouts.
- Any always-on telemetry, background upload, scheduled report, silent send, upload endpoint, `--send` flag, relay or push of the report, or any Rust code that sends it.
- Any usage, adoption, content, identity or secret field in the report; free text fields; screenshots, logs or file attachments; a per-install id; the pack name; the update bucket.
- A helper-side receiver, ticket system, remote control or screen sharing.
- Email, QR or link sharing of the report.
- Rollout reporting (which hosts updated), automatic rollback of a withdrawn version, a rollout dashboard, per-host holds, or rollout on the `main` channel.
- Changes to the phone's existing `rollout` and `withdrawn` handling or to `android-withdraw.yml`.
- Changes to `SettingsWords.copyDetails`, the "What HQ noticed" counters or the backup details sheet.
- A change to WS2's pack schema beyond two allowlist keys.
