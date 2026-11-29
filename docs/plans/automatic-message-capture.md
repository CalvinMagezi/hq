# WS6 plan: automatic message capture

> Planning note written 2026-11-29. Spikes S2 to S4 have not been run, so anything that depends on them is an assumption. Check paths and lines before relying on them.

Repo: `<local-path>`, checked at `9bfef8ef` (`origin/main` `f5c38b4d` adds only `crates/hq-books`, which this plan does not touch). Two pull requests in order: **PR 1 Rust** (one-time-code drop, unreadable count, capture route), **PR 2 Android** (receiver, switch, catch-up, status). Order in the brief: after WS5, S3 and S4.

Read first: root `CLAUDE.md`, `crates/hq-finance/CLAUDE.md` (no path to a model, index or network; counts never text; real messages never in the repo; drafts not facts), `docs/finance/README.md` ("Where a copy can be", `:43`), `crates/hq-web/CLAUDE.md`.

## Goal

Payment messages from the allowlisted senders arrive as drafts without approving each import. No model ever sees them. A message that cannot be parsed becomes a count, never a guess.

## What exists (verified)

- `crates/hq-finance`: depends on `chrono`, `regex`, `serde*` only; `tests/boundary.rs` forbids model, vault, db, agent, web, relay, bridge, mcp, HTTP and `tokio` crates. `parse::TRANSACTION_SENDERS` (`src/parse.rs:13`), `parse` returns `None` for a non transaction (`:248`), `store::import_messages(vault, messages, senders) -> Receipt` drops senders outside the list before parsing and writes `_data/finance/ledger.md` atomically under one lock (`src/store.rs:13`, `:47-84`). `Receipt { seen, ignored, transactions, added, waiting_for_review }` (`:26-38`). The one-time-code rule exists only in the redactor (`src/redact.rs:32` `OTP_MARKER`, `:38-41`); the import path does not drop those messages before parsing.
- Web: `POST /api/finance/import/{action_id}` takes messages only for an approved, acknowledged chat device action, senders from the action's payload (`crates/hq-web/src/finance_api.rs:22`, `:28-33`, `:79-124`), counts only reply (`settle_body`, `:67`), body never logged. Mounted at `crates/hq-web/src/router.rs:710`. Tests in `finance_api_tests.rs` (`the_route_needs_the_web_sign_in` `:71`, `a_phone_cannot_widen_the_senders_it_was_told_to_read` `:151`).
- Android: READ_SMS declared (`AndroidManifest.xml:16`), asked only on Settings, Finance (`ui/settings/FinanceScreens.kt:39`, ask at `:69`). `AndroidSmsReader.read(senders, sinceMs, max)` reads `content://sms/inbox` for listed senders only (`finance/FinanceAndroid.kt:14-50`). `FinancePrefs` holds the switch, last mark and last counts (`:64-147`, `setEnabled` `:69`, `recordImport` `:98`). Allowlist on the phone `FinanceLimits.ALLOWED_SENDERS` (`finance/FinanceImport.kt:28`). `HubService` is a sticky foreground service (`apps/android/app/src/main/java/example/hq/spike/HubService.java:251-291`), and `BootReceiver` starts it on boot (`.../BootReceiver.java`, manifest `:93`). No `RECEIVE_SMS`, no SMS receiver, no WorkManager.

(Android paths under `ui/` and `finance/` are relative to `apps/android/app/src/main/kotlin/example/hq/spike/`.)

## Spike results assumed

| Spike | Assumed | If different |
|---|---|---|
| S3 | On a sideloaded install both SMS permissions can be granted after the restricted settings step, and the grant survives updates and reboots. | If SMS cannot be granted at all on a release, automatic capture is unavailable there; the switch is shown disabled with one plain line (`finance_auto_unavailable`). Nothing else changes. |
| S3 | `RECEIVE_SMS` and `READ_SMS` are gated together. | If gated separately, the switch asks both in one request after WS3's gate step and shows which one is missing. |
| S4 | A manifest receiver for `SMS_RECEIVED` fires when the app is in the background, swiped away and after reboot; force stop stops it (platform rule). | See the S4 table in `phone-spike-runbooks.md`. Worst case (does not fire reliably even with `HubService` running): drop the receiver and `RECEIVE_SMS`; capture is the catch-up read only, on app open, on boot and hourly while `HubService` runs. The tests named "receiver" become "hourly read" tests. |
| S4 | No extra foreground service is needed: `HubService` already is one. | The brief allows a foreground service only if S4 shows it is needed. Even then, reuse `HubService` rather than add one. |

## Design (shortest that meets "done when")

1. **Rust, `hq-finance` (no new dependency).** Move the one-time-code test to `parse::is_one_time_code(body) -> bool` (same marker), used by both `redact` and `import_messages`. `import_messages` drops those before parsing and counts them; it also counts kept messages that gave no draft as `unreadable`. Nothing guesses.
2. **Rust, `hq-web`.** A new owner only route `POST /api/finance/capture` that takes up to 50 messages and imports them with the server's own `TRANSACTION_SENDERS` (the phone cannot widen them), replying with counts only. Same sign in and origin guard as `/api/finance/import`, same "body never logged" rule. No config key: the route does nothing unless a phone posts to it, and only the phone's opt in switch makes it post.
3. **Android receiver, disabled by default.** `SmsCaptureReceiver` is declared with `android:enabled="false"` and turned on and off with `PackageManager.setComponentEnabledSetting` by the new switch. On `SMS_RECEIVED` it keeps only parts from allowlisted senders, drops one-time-code bodies, and posts them with `goAsync()` to the capture route on the phone's own HQ. Text is held in memory only for that call. If the post fails, it sets `catchUpNeeded` (a boolean, no text).
4. **Catch-up.** When the switch is on and `catchUpNeeded` is set, or on `HubService` start and boot, read the inbox since the last mark with the existing `AndroidSmsReader` and post through the same route. The ledger's own dedupe (`ledger::import`) drops repeats.
5. **Status, counts only.** `FinancePrefs` keeps today's and the last capture's counts (`added`, `unreadable`, `one_time_codes`, `ignored`, `waiting_for_review`) and the time of the last capture. Settings, Finance shows them.

## New types and signatures

### Rust lane (PR 1)

`crates/hq-finance/src/parse.rs`:

```rust
/// One-time-code messages are never parsed, stored or counted as anything but a count.
pub fn is_one_time_code(body: &str) -> bool; // body.contains("<#>"), the rule redact.rs:39 uses today
```

`crates/hq-finance/src/redact.rs:38-41`: call `crate::parse::is_one_time_code` instead of its own constant (behaviour unchanged).

`crates/hq-finance/src/store.rs`:

```rust
pub struct Receipt {
    pub seen: usize, pub ignored: usize, pub transactions: usize, pub added: usize, pub waiting_for_review: usize,
    /// Allowlisted messages dropped as one-time codes before parsing.
    pub one_time_codes: usize,
    /// Allowlisted messages that gave no draft. Counted, never guessed.
    pub unreadable: usize,
}
```

`import_messages` (`:47`): after the sender filter, split off `is_one_time_code` bodies; `unreadable = kept - one_time_codes - drafts.len()`. The existing `settle_body` (`finance_api.rs:67`) is unchanged, so the chat import reply keeps its exact keys.

`crates/hq-web/src/finance_api.rs` (124 lines today; the new handler adds about 60):

```rust
pub(crate) const CAPTURE_PATH: &str = "/api/finance/capture";
const MAX_CAPTURE_MESSAGES: usize = 50;
const MAX_CAPTURE_BODY_BYTES: usize = 64 * 1024;
async fn capture_handler(State(state): State<Arc<WsState>>, Json(upload): Json<Upload>) -> Response;
fn capture_body(r: &Receipt) -> Value; // {"v":1,"seen","ignored","transactions","added","waiting_for_review","one_time_codes","unreadable"}
```

`routes` (`:28`) adds `.route(CAPTURE_PATH, post(capture_handler).layer(DefaultBodyLimit::max(MAX_CAPTURE_BODY_BYTES)))`. Senders come from `hq_finance::parse::TRANSACTION_SENDERS`, never from the request. Errors are fixed words (`ledger_not_written`, `too_many_messages`). One `tracing::info!(phase = "finance_capture")` line with counts only.

### Android lane (PR 2)

- `AndroidManifest.xml`: `<uses-permission android:name="android.permission.RECEIVE_SMS"/>` next to `:16`, and

  ```xml
  <receiver android:name=".finance.SmsCaptureReceiver" android:exported="true" android:enabled="false"
            android:permission="android.permission.BROADCAST_SMS">
    <intent-filter><action android:name="android.provider.Telephony.SMS_RECEIVED"/></intent-filter>
  </receiver>
  ```
  Update the comment at `:15` to say "on request, or as they arrive when the owner turns that on".
- `finance/SmsCapture.kt` (new): pure rules, testable on the JVM.

  ```kotlin
  object SmsCapture {
      const val MAX_PER_POST = 50
      fun isOneTimeCode(body: String): Boolean            // "<#>", same rule as hq-finance
      fun keep(parts: List<FinanceMessage>): List<FinanceMessage>  // allowlisted (FinanceLimits.ALLOWED_SENDERS_LOWER) and not one-time code; multi part bodies joined per sender and timestamp
      fun setEnabled(context: Context, on: Boolean)       // component state + FinancePrefs.setAutoCapture; off also clears catchUpNeeded
      fun isEnabled(context: Context): Boolean            // reads the component state, the source of truth
  }
  ```
- `finance/SmsCaptureReceiver.kt` (new): `class SmsCaptureReceiver : BroadcastReceiver` with `onReceive` → `Telephony.Sms.Intents.getMessagesFromIntent` → `SmsCapture.keep` → `goAsync()` and a coroutine with a 9 s timeout → `HqClient.postFinanceCapture`. On any failure `FinancePrefs.markCatchUp()`. Never logs a body, sender or exception message (same rule as `AndroidSmsReader`, `FinanceAndroid.kt:33-36`).
- `finance/FinanceCatchUp.kt` (new): `object FinanceCatchUp { suspend fun run(context): FinanceCounts? }` uses `AndroidSmsReader.read(ALLOWED_SENDERS, FinanceWindow.startMs(now, if (lastMark == null) 1 else null, lastMark), 500)` (`FinanceWindow`, `finance/FinanceImport.kt:157-165`; with no mark it would otherwise read 90 days) then posts in chunks of 50. Called from `HubService.onStartCommand` once per start (one line), and when Settings, Finance opens.
- `data/HqClient.kt` near `:434`: `suspend fun postFinanceCapture(payload: JSONObject): JSONObject` to `/api/finance/capture`.
- `finance/FinanceAndroid.kt`: `FinancePrefs` gains `autoCapture()`, `setAutoCapture(on)`, `markCatchUp()`, `catchUpNeeded()`, `recordCapture(atMs, counts)`, `capturedToday(nowMs): FinanceCounts`; `setEnabled(false)` (`:69`) also turns automatic capture off. `FinanceCounts` gains `oneTimeCodes` and `unreadable` with default 0 so `fromJson` still reads the chat import reply.
- `ui/settings/FinanceScreens.kt`: a second switch under the existing one, shown only when the first is on: "Add payment messages as they arrive". Turning it on asks `RECEIVE_SMS` and `READ_SMS` together (after WS3's gate step if S3 needs one). A counts line: "Today: {added} added, {unreadable} could not be read, {codes} codes skipped". All sentences in `apps/strings/en.yaml` (`finance_auto_*`), generator run, never merged by hand.

## Done when, as named tests

| Done criterion | Test |
|---|---|
| Finance boundary test unchanged and green | `crates/hq-finance/tests/boundary.rs` is not edited; `git diff --stat` on it is empty in both PRs, and CI runs it. `crates/hq-finance/Cargo.toml` `[dependencies]` unchanged. |
| A message that cannot be parsed becomes a count, never a guess | `hq-finance` `store::tests::an_unparsable_allowlisted_message_is_counted_unreadable_and_adds_no_row` (ledger byte equal before and after). `hq-web` `finance_api_tests::capture_counts_an_unreadable_message_and_writes_nothing`. |
| One-time-code messages dropped | `store::tests::a_one_time_code_message_is_dropped_before_parsing` (a body that would otherwise parse as a transaction plus the marker: `transactions == 0`, `one_time_codes == 1`). Android `SmsCaptureTest.oneTimeCodesAreNeverKept`. |
| Drafts added, counts only status | `finance_api_tests::capture_adds_drafts_and_replies_with_counts_only` (reply keys are exactly the eight count keys; every value is a number; ledger rows have status draft). `FinancePrefsTest.captureCountsAreNumbersOnly`. |
| Turning the switch off removes the receiver | Robolectric `SmsCaptureTest.theReceiverIsDisabledInTheManifest` (parses the merged manifest: `enabled="false"`), `switchOnEnablesAndOffDisablesTheReceiver` (`ShadowPackageManager` component state), `offClearsCatchUp`, `turningFinanceOffTurnsCaptureOff`. |
| Fixtures redacted only | New fixtures come from `cargo run -p hq-finance --example redact`. `crates/hq-finance/tests/corpus.rs` already has `no_one_time_code_reaches_a_fixture` (`:62`); add `every_fixture_is_redacted`: each fixture body contains only words in `redact::VOCAB` or `<NAME>` (make `VOCAB` `pub(crate)` plus a `#[doc(hidden)] pub fn in_vocab` if the test needs it). Android tests use synthetic bodies made from the same vocabulary and the placeholder sender ids already in `FinanceLimits`. |

## Security and privacy boundaries (each a test)

- **No model, ever.** Boundary test above; `capture_handler` imports only `hq_finance` and `axum`; `finance_api_tests::capture_never_touches_the_agent` (the test state has no provider; a capture still succeeds). The reply has no text field.
- **The phone cannot widen the senders.** `finance_api_tests::capture_ignores_a_sender_outside_the_server_list` (a message from a sender not in `TRANSACTION_SENDERS` is `ignored` and adds no row, even if it would parse).
- **Owner sign in only.** `finance_api_tests::capture_needs_the_web_sign_in` and `capture_refuses_an_mcp_key` (mirrors `the_route_needs_the_web_sign_in`, `:71`).
- **Bounded.** `capture_refuses_more_than_fifty_messages` (413) and the 64 KiB body limit.
- **No text at rest outside the SMS inbox and the ledger.** `FinancePrefsTest.prefsHoldNoMessageText` (after a capture, every stored value is a number, a boolean or a time). `SmsCaptureReceiverTest.aFailedPostMarksCatchUpAndStoresNothingElse`.
- **Nothing logged.** `finance_api_tests::capture_logs_counts_only` (capture `tracing` output with a test subscriber; no body, sender or amount string appears). Android: `SmsCaptureReceiver` contains no `Log.` call with a variable argument (a source scan test in `SmsCaptureTest`, like `adoption_stays_local`).
- **Stock HQ unchanged with nothing switched on.** The receiver ships disabled; `SmsCaptureTest.aFreshInstallHasTheReceiverOff`. The chat approved import keeps its reply shape: existing `finance_api_tests` pass untouched.

## Files by lane

- **Rust (PR 1):** `crates/hq-finance/src/{parse.rs, redact.rs, store.rs}`, `crates/hq-finance/tests/corpus.rs`, `crates/hq-web/src/{finance_api.rs, finance_api_tests.rs}`, `docs/finance/README.md` ("From the phone" and "Where a copy can be": the phone's receiver holds text in memory only for one post), `changelog.d/finance-auto-capture.added.md`.
- **Android (PR 2):** `AndroidManifest.xml`, `finance/{SmsCapture.kt, SmsCaptureReceiver.kt, FinanceCatchUp.kt, FinanceAndroid.kt, FinanceImport.kt}`, `data/HqClient.kt`, `ui/settings/FinanceScreens.kt`, `apps/android/app/src/main/java/example/hq/spike/HubService.java` (one catch-up call), `apps/strings/en.yaml` and generated outputs, tests under `apps/android/app/src/test/kotlin/example/hq/spike/finance/`.
- **Web app:** none.

## Build footprint

PR 1: `cargo check -p hq-finance -p hq-web`, `cargo nextest run -p hq-finance -p hq-web`, then CI gates. PR 2: Android unit tests and lint in CI; strings generator.

## Risks

- **A spoofed sender name** reaches the ledger as a draft. Existing limit (`parse.rs:10-12`): the owner confirms every row. Unchanged.
- **Receiver posts before HQ is up** after a boot. Catch-up on `HubService` start covers it; the ledger dedupes.
- **Multi part messages** arrive as several PDUs; `keep` joins parts by sender and timestamp before posting. Tested by `SmsCaptureTest.multiPartBodiesAreJoined`.
- **Two allowlists** (Rust `TRANSACTION_SENDERS`, Kotlin `ALLOWED_SENDERS`) can drift. `SmsCaptureTest.phoneListMatchesTheServerList` reads `crates/hq-finance/src/parse.rs` from the repo path and compares (same pattern as other source scan tests); the server list is the one that counts.
- **A new install permission** (`RECEIVE_SMS`) appears in the package's permission list even when the switch is off. Not asked unless the person turns the switch on.

## Open questions (default taken)

1. Write drafts to the finance ledger or to the books ledger (WS5)? **Default: the finance ledger**, as the brief says "the existing parser". A books bridge is separate work.
2. Server side opt in key as well as the phone switch? **Default: no.** The route is owner only and imports only from the server's allowlist; the phone switch is the opt in.
3. Notify the person on each capture? **Default: no.** The daily review list (WS8) is where drafts are seen.
4. How far back the first catch-up reads: **since the last mark, else 1 day** (not the 90 days of the first chat import), so turning capture on does not import history unasked.

## Explicitly not built

Reading any other sender. A new foreground service. Notification listener access. Any model call, summary or categorisation of messages. Automatic confirmation. Changes to `hq-books`.
