# WS3 plan: first run for non technical people

> Planning note written 2026-11-29. Spikes S2 to S4 have not been run, so anything that depends on them is an assumption. Check paths and lines before relying on them.

Repo: `<local-path>`, checked at `9bfef8ef` (`origin/main` `f5c38b4d` adds only `crates/hq-books`). Brief order: step 5, after WS1 (provisioned access) and WS2 (packs); it also uses WS6's capture switch when present. Three pull requests in order: **PR 1 Android** (strings to the catalogue, step list, no behaviour change), **PR 2 Rust** (pack field and provision payload carry the phone's steps), **PR 3 Android** (provisioned path, permissions page, sideload gate, first action).

Read first: root `CLAUDE.md` (strings generator rule, gates, identity rule), `crates/hq-bridge/CLAUDE.md` (PR 2), `docs/FIRST_RUN.md`, `person-spending-scope.md` (PR b, provisioning), `deployment-packs.md` (manifest, `PackView`, `PackStore`, `PackStrings`).

## Goal

From install to a first useful action in one sitting, with no jargon and no key screen when someone the person trusts has provisioned access.

## What exists (verified)

(Android paths are relative to `apps/android/app/src/main/kotlin/example/hq/spike/`.)

- Steps: `enum class Step { Welcome, Moved, Model, Chat, Notify, Start, Restore }` (`ui/firstrun/FirstRun.kt:15`); fixed rules `FirstRunLogic.decide` (`:27`), `next` (`:35-43`), `back` (`:45-53`); `FirstRunStore` keeps the step name and done flag, never a credential (`:56-103`). Saved steps are stored by name, so new enum entries do not break old saves.
- Screens: `FirstRunHost` switches on the step (`ui/firstrun/FirstRunScreens.kt:64-80`); `WelcomeStep` (`:83`), `ModelStep` (`:103`), `StartStep` (`:152`), `RestoreStep` (`:166`). View model: `onNewHq = { go(Step.Model) }` (`ui/firstrun/FirstRunViewModel.kt:60`), `go` (`:152`), `modelNext` (`:177`), `start` (`:210`).
- Words: most first run sentences are Kotlin constants in `ui/firstrun/FirstRunWords.kt:4-84`, not in the catalogue; only some come from `apps/strings/en.yaml` (`welcome_restore`, `welcome_moving_hint`, `moved_*`). The lint rule `HqInlineText` catches literals in `Text(...)` only (`apps/android/lint-checks/src/main/kotlin/example/hq/lint/InlineTextDetector.kt`, enabled at `apps/android/app/build.gradle.kts:156`), so constants pass it.
- Tests: `apps/android/app/src/test/kotlin/example/hq/spike/ui/firstrun/FirstRunTest.kt` (`eachButtonLeadsToTheNextScreen` `:34`, and others).
- Permissions: READ_SMS is asked only on Settings, Finance (`ui/settings/FinanceScreens.kt:69`). The manifest also declares CAMERA, POST_NOTIFICATIONS, READ/WRITE_CALENDAR, READ_CONTACTS, RECORD_AUDIO (`AndroidManifest.xml:3-21`).
- WS1 PR b adds `Purpose::Provision`, a `ProvisionPayload { provider, api_key, default_model }` and an Android receive screen under `ui/pairing/` (`person-spending-scope.md`, "PR b"). WS2 adds `hq-pack`, `pack.yaml` with `first_run` (web ids only), `GET /api/pack`, `PackStore` and `PackStrings` on Android (`deployment-packs.md`, PRs 2, 4, 5).

## Spike results assumed (S3)

| Assumed | If different |
|---|---|
| On Android 13 and 14, an app installed from a downloaded file is refused SMS permissions until the person allows restricted settings in the app's system page; the in app updater does not clear it. | **No restriction anywhere:** the Gate step is never shown (`SideloadGate.needed` returns false), its strings stay for later releases. **Cleared by an update:** Gate still shown on first install; one extra line says it will not come back. |
| The way through is: app's system page, three dot menu, "Allow restricted settings", confirm with the screen lock. The menu item appears only after the app has asked once. | The Gate step's steps list is built from the recorded wording, one variant per Android version (catalogue keys `fr_gate_path_13`, `fr_gate_path_14`). If the menu exists before any ask, the Gate step skips the first ask. |
| Vendor skins name the menu item the same as stock. | One line "On some phones this menu has a different name" plus a task for per vendor wording. No per vendor screens. |
| SMS can be granted at all after the gate. | The messages step is removed from the pack's allowed ids for that release and the permissions page says plainly that this phone cannot let HQ read payment messages. |

The exact system wording comes from `docs/plans/sideload-permissions-findings.md`. Until it exists, PR 3's gate strings carry the text "[from S3]" and a test (`gateWordsAreFromTheSpike`) fails while any catalogue value contains it, so PR 3 cannot merge before S3.

## Design (shortest that meets "done when")

1. **Catalogue first (PR 1).** Move every `FirstRunWords` constant and the `checkFailed`/`restoreFailedWith` texts into `apps/strings/en.yaml` as `fr_*` keys; screens use `stringResource`, the view model uses `getApplication<Application>().getString(...)`. Delete `FirstRunWords.kt`. Same words, so nothing a person sees changes.
2. **Steps as a list (PR 1).** A `FirstRunPlan` holds the ordered steps. `FirstRunLogic.next`/`back` take a plan, defaulting to the stock plan, which reproduces today's table exactly. The Moved, Restore, Chat and Notify special cases stay as they are.
3. **A pack sets the optional steps (PR 2).** WS2's manifest gains `phone_first_run: [permissions, messages, first_action]` (any subset, in that relative order; `first_action` must be last). Absent means stock. WS1's provision payload gains an optional `pack` (the owner's `pack.yaml` text, at most 16 KiB) so a fresh phone gets the pack in the same in person scan. The phone validates it with `libhq.so pack view <dir>`, a new subcommand next to WS2's `validate` (`deployment-packs.md`, `PackAction`) that validates and then prints the `PackView` JSON, exit 1 on any problem, keeps it only if valid, then `PackStore` applies brand and words at once and the steps come from `PackView.phone_first_run`.
4. **Provisioned path (PR 3).** When WS1's receive screen stores a key, it calls `FirstRunStore.markProvisioned()`. Then `Model` is replaced by `Provisioned`: one screen, "HQ is ready to think. Someone you trust set it up for you." with Next. No service name, key, model or address is shown. The Start screen uses a simpler body on this path.
5. **Permissions page (PR 3).** One screen listing, in plain words, for each thing the phone may be asked (notifications, camera, microphone, contacts, calendar, messages): what HQ may read, and what it never will. It asks nothing itself, except notifications (one button). Rows come from a fixed table in code; strings from the catalogue.
6. **Messages step with the sideload gate (PR 3).** Asks `READ_SMS` and, when WS6 is present, `RECEIVE_SMS` in one request. If the request comes back refused with no dialog shown and `SideloadGate.needed(...)` is true, it shows the Gate screen: the exact path from S3 as numbered lines, a button that opens the app's system page (`Settings.ACTION_APPLICATION_DETAILS_SETTINGS`), and "I've done this" which asks again. If granted and WS6 is present, a second button turns on "Add payment messages as they arrive" (the person's tap is the opt in; never on by default).
7. **First action (PR 3).** After Start, one screen with two big choices: "Ask HQ something" (opens chat with a suggested question from the catalogue) and "Save a note" (opens capture). A pack changes their words through WS2 string overrides. Choosing either finishes the flow.

## New types and signatures

### PR 1 (Android)

`ui/firstrun/FirstRunPlan.kt` (new):

```kotlin
enum class OptionalStep(val id: String) { Permissions("permissions"), Messages("messages"), FirstAction("first_action") }

data class FirstRunPlan(val optional: List<OptionalStep> = emptyList()) {
    /** Welcome, Model or Provisioned, Permissions?, Messages?, Start, FirstAction?. */
    fun path(provisioned: Boolean): List<Step>
    fun next(step: Step, provisioned: Boolean): Step
    fun back(step: Step, provisioned: Boolean, moved: Boolean): Step
    companion object {
        val STOCK = FirstRunPlan()
        /** Unknown ids and bad order are dropped (the server validated already; the phone never trusts it blindly). */
        fun fromIds(ids: List<String>?): FirstRunPlan
    }
}
```

`ui/firstrun/FirstRun.kt`: `Step` gains `Provisioned, Permissions, Messages, Gate, FirstAction` appended at the end (`:15`). `FirstRunLogic.next(step, plan = FirstRunPlan.STOCK, provisioned = false)` and `back(step, moved, plan, provisioned)` delegate to the plan for the new steps and keep today's branches for Moved, Restore, Chat, Notify. `FirstRunStore` gains `provisioned()`, `markProvisioned()`, `planIds()`, `savePlanIds(ids)`.

### PR 2 (Rust)

- `crates/hq-pack` (WS2): `Manifest` gains `#[serde(default)] pub phone_first_run: Option<Vec<PhoneStep>>` with `#[serde(rename_all = "snake_case")] pub enum PhoneStep { Permissions, Messages, FirstAction }`; validation `refuses_first_action_not_last`, `refuses_a_repeated_phone_step`. `PackView` gains `phone_first_run`. WS2's `PackAction` gains `View { dir: PathBuf }`: run the same checks as `Validate`, print problems and exit 1 on any, else print `serde_json::to_string(&PackView)` as one line.
- `crates/hq-bridge/src/provision.rs` (WS1): `ProvisionPayload` gains `#[serde(default)] pub pack: Option<String>`; `parse_payload` refuses more than 16 KiB. The phone never runs anything from it: it is written as `hqhome/pack/pack.yaml` and checked with `hq pack view`, which runs WS2's validator and refuses anything but data (WS2).
- `crates/hq-cli` provision give (WS1): `--pack <dir>` reads the owner's `pack.yaml` after `hq pack validate`.

### PR 3 (Android)

- `ui/firstrun/FirstRunSteps.kt` (new, keeps `FirstRunScreens.kt` under its size): `ProvisionedStep`, `PermissionsStep`, `MessagesStep`, `GateStep`, `FirstActionStep`.
- `ui/firstrun/PermissionFacts.kt` (new): `data class PermissionRow(val id: String, val androidPermissions: List<String>, @StringRes val title: Int, @StringRes val mayRead: Int, @StringRes val never: Int)`; `val ROWS: List<PermissionRow>`.
- `ui/firstrun/SideloadGate.kt` (new): `object SideloadGate { fun needed(sdk: Int, packageSource: Int?, refusedWithoutDialog: Boolean): Boolean; fun packageSource(context): Int?; fun settingsIntent(context): Intent }`. `packageSource` uses `PackageManager.getInstallSourceInfo(...).packageSource` on API 33+ (null below). `needed` is true on API 33+ when the source is `PACKAGE_SOURCE_LOCAL_FILE` or `PACKAGE_SOURCE_DOWNLOADED_FILE`, or when the ask was refused without a dialog; the exact rule is adjusted to the S3 table.
- `ui/firstrun/ProvisionApply.kt` (new): `object ProvisionApply { fun applyPack(context, yaml: String): PackViewJson? }` writes the file, runs `libhq.so pack view` (same `ProcessBuilder` pattern and `RestoreLogic.env` as `ui/firstrun/Restore.kt:40-50`), deletes the file on refusal, appends `pack: <abs dir>` to `hqhome/config.yaml` only on success, then `PackStore.save` and `FirstRunStore.savePlanIds`.
- `ui/pairing/` (WS1's receive screen): on success call `FirstRunStore.markProvisioned()` and `ProvisionApply.applyPack` when the payload had a pack.
- Catalogue keys: `fr_provisioned_*`, `fr_permissions_*` (title, intro, and per row `fr_perm_<id>_title|may|never`), `fr_messages_*`, `fr_gate_*` (including `fr_gate_label_*` holding the phone's own words from S3), `fr_first_action_*`, `fr_start_body_simple`.

## Done when, as named tests

| Done criterion | Test or check |
|---|---|
| Three people who have never used HQ finish it on three handsets and complete a first action unaided | Manual trial, protocol and results in `docs/plans/first-run-trial.md` (new): three people, three handsets (at least one Android 13 and one 14), owner provisions in person, the person is handed the phone with no instructions, observer records time, every hesitation over 10 s and every question asked. Pass: all three reach the first action with no help. Automated stand in: Robolectric Compose test `FirstRunJourneyTest.aProvisionedPersonReachesAFirstActionWithoutTyping` (fake provision, pack with all three optional steps, granted permissions; walks Welcome to FirstAction by tapping only; asserts no text field was shown). |
| Every string is in the catalogue | `FirstRunCatalogueTest.thereIsNoFirstRunWordsObject` (`Class.forName("example.hq.spike.ui.firstrun.FirstRunWords")` fails), `noStringConstantsWithWordsInFirstRun` (source scan of `ui/firstrun/*.kt` for `const val` or top level `val` assigned a literal with two letter words and a space; file names and env names do not match), `everyStepsStringIdsResolve`. Lint `HqInlineText` stays on. |
| No jargon | `FirstRunCatalogueTest.theProvisionedPathUsesNoTechnicalWords`: for every step in `FirstRunPlan(all).path(provisioned = true)`, its string ids (from a `stepStrings(step)` table in `FirstRunSteps.kt`) resolve to text containing none of: API, key, token, model, backend, server, URL, config, provider, sideload, APK, permission (case insensitive, whole words). `fr_gate_label_*` (the phone's own labels) are exempt. |
| Nothing technical when access is provisioned | `FirstRunPlanTest.aProvisionedPathNeverShowsTheModelStep`, `FirstRunJourneyTest.theProvisionedScreenNamesNoService` (no provider label, no key text, no base URL on screen). |
| Steps a pack can set | `FirstRunPlanTest.stockPlanMatchesTodaysTableForEveryStep` (every `Step` entry, `next` and `back` equal to the old `when` tables copied into the test), `aPackOrderIsKept`, `unknownIdsAreDropped`, `firstActionIsAlwaysLast`. Rust `hq-pack`: `phone_first_run_round_trips`, `refuses_first_action_not_last`, `refuses_an_unknown_phone_step` (existing `deny_unknown_fields` behaviour). |
| A permissions page in plain words saying what HQ may read and never will | `PermissionFactsTest.everyRuntimePermissionInTheManifestHasARow` (reads the app's requested permissions from `PackageManager`; each one whose `PermissionInfo` protection is dangerous under Robolectric, or that is on a fixed runtime permission list in the test if Robolectric does not report it, appears in some row), `everyRowHasMayAndNever`. |
| The sideload gate with the exact S3 path | `SideloadGateTest.neededForDownloadedAndLocalFileSourcesOnAndroid13Up`, `notNeededBelow33`, `aSilentRefusalShowsTheGate`, `gateWordsAreFromTheSpike` (no catalogue value contains "[from S3]"). |

## Security and privacy boundaries (each a test)

- **The pack carries data only, checked before use.** `ProvisionApplyTest.anInvalidPackIsDeletedAndConfigUntouched` (fake runner returns refusal; `config.yaml` byte equal, no `pack/` dir). `aPackIsNeverExecuted` (the only process started is `libhq.so pack view <dir>`; asserted on the built command). Rust: `parse_payload_refuses_a_pack_over_16_kib`.
- **No credential on any first run screen or store.** Existing promise (`FirstRun.kt:56`); `FirstRunStoreTest.prefsHoldNoKeyAfterProvisioning` (after `markProvisioned`, the first run prefs hold only step, done, moved and plan ids). The key is stored by WS1's code path, sealed as today.
- **No permission is asked without a tap.** `FirstRunJourneyTest.noPermissionIsRequestedOnEntry` (entering Permissions or Messages requests nothing until a button is tapped).
- **Automatic capture is never on by default.** `FirstRunJourneyTest.messagesStepDoesNotTurnOnCaptureByItself` (permission granted, no tap on the capture button: `SmsCapture.isEnabled` is false).
- **Stock unchanged with no pack and no provisioning.** `stockPlanMatchesTodaysTableForEveryStep` plus the existing `FirstRunTest` cases unchanged. The welcome screen is unchanged: provisioning starts from WS1's `hqpair://` link door, not a new button.

## Files by lane

- **Android (PR 1, PR 3):** `ui/firstrun/{FirstRun.kt, FirstRunScreens.kt, FirstRunViewModel.kt, FirstRunParts.kt, KeyCheck.kt, Restore.kt, StoredKeysPage.kt}` (word references only), delete `ui/firstrun/FirstRunWords.kt`, `ui/settings/{SettingsBackup.kt, SettingsScreens.kt, SettingsSearch.kt, SettingsNoticed.kt, SettingsNotifications.kt, SettingsViewModel.kt}` (they reference `FirstRunWords` today), new `ui/firstrun/{FirstRunPlan.kt, FirstRunSteps.kt, PermissionFacts.kt, SideloadGate.kt, ProvisionApply.kt}`, `ui/pairing/` (one call each from WS1's receive screen), `apps/strings/en.yaml` and generated outputs, tests under `apps/android/app/src/test/kotlin/example/hq/spike/ui/firstrun/`, `docs/FIRST_RUN.md` (a section "Set up by someone you trust" and the gate path), `docs/plans/first-run-trial.md`, `changelog.d/first-run-plain.changed.md`.
- **Rust (PR 2):** `crates/hq-pack/src/*` (field, view, validation), `crates/hq-cli/src/commands/pack.rs` (WS2's file; `View`), `crates/hq-bridge/src/provision.rs` and `crates/hq-cli/src/commands/provision.rs` (WS1's files; optional pack). Docs: WS2's pack page, `docs/security/PAIRING.md` (payload size and pack row).
- **Web:** none. WS2's web `first_run` handling is not touched.

## Build footprint

PR 1 and PR 3: Android unit tests and lint in CI; `bun scripts/strings/build.ts`. PR 2: `cargo check -p hq-pack -p hq-bridge -p hq-cli`, `cargo nextest run -p hq-pack -p hq-bridge -p hq-cli`.

## Risks

- **Depends on three other workstreams** (WS1 PR b, WS2, WS6). PR 1 depends on none and can land early. PR 2 waits for WS1 PR b and WS2 PR 2. PR 3's messages step degrades to permissions only if WS6 has not landed.
- **WS10 also edits `FirstRunViewModel.restore()`** (words choice, go to Model when no key). Whichever lands second rebases; with this plan the post restore step becomes `plan.next(Step.Restore, provisioned)`.
- **S3 wording varies by release.** Version keyed gate strings; a release not in the findings shows the 14 variant plus the "different name" line.
- **Catalogue move touches many lines.** No word changes in PR 1, so screenshot tests (if any) stay equal; reviewers check the diff of `en.yaml` only adds keys.
- **The usability trial is the real gate** and cannot run in CI. It must run with the release build from the updater, not a debug build.

## Open questions (default taken)

1. Add a "Someone set this up for me" button on Welcome? **Default: no**, stock Welcome unchanged; the owner's QR opens the app through the link door. Revisit after the trial.
2. Should the pack choose the first action's destination? **Default: no**, two fixed choices; words come from string overrides.
3. Ask notifications on the permissions page? **Default: yes, one button**, because a person who never sees a reminder never comes back. Other permissions stay with their features.
4. Gate for vendor skins that differ: **default: one generic line**, no per vendor screens.

## Explicitly not built

New languages. A gateway or token service (WS1 "not now"). Per vendor gate screens. Turning on backups or automatic capture without a tap. A store listing. Changes to the web Get started list. A welcome screen redesign.
