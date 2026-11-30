# WS10 plan: backup on a phone

> Planning note written 2026-11-29. Spikes S2 to S4 have not been run, so anything that depends on them is an assumption. Check paths and lines before relying on them.

Repo: `<local-path>`, checked at `9bfef8ef` (`origin/main` is `f5c38b4d`, which only adds `crates/hq-books`; nothing here touches it). One branch, two lanes, landed as two pull requests in order: **PR 1 Rust** (phrase key, CLI, exit code), **PR 2 Android** (setup, mirror to a chosen folder, second copy prompt, restore with words). PR 2 depends on PR 1's CLI shape only.

Read first: root `CLAUDE.md` (gates, 1,500 line cap, `changelog.d`, `docs/techdebt`, strings generator rule, privacy boundaries are tests). There is no `CLAUDE.md` in `crates/hq-backup`, `crates/hq-cli` has one (`crates/hq-cli/CLAUDE.md`), Android has none; `docs/BACKUP.md` is the area's rule book.

## Goal

A lost phone restores from a folder and a short phrase. The person never sees a key file, never types a passphrase they made up, and is told plainly that nobody can recover a lost phrase.

## What exists (verified)

- `hq-backup`: archives sealed with ChaCha20-Poly1305 under a key from a key file (`KdfParams::None`) or a passphrase (Argon2id, per archive salt in the header) (`crates/hq-backup/src/crypto.rs:21-40`, `key.rs:20-34` default cost 64 MiB, 3 passes, 1 lane). `Secret` is `Passphrase | Key`, wiped on drop, never printed (`key.rs:64-80`). `Secret::passphrase` (`:83`), `key_file` (`:105`), `generate_key_file` (`:119`), `derive` (`:133`). A wrong key is `BackupError::Decrypt` with "the passphrase or key is wrong, or the backup was changed or damaged" (`error.rs:11-13`).
- CLI: `SecretArgs { key_file, passphrase_file, passphrase_env }` (`crates/hq-cli/src/commands/backup.rs:18-28`), `fn secret` (`:114-138`), `restore` (`:242`). Errors exit 1 through `main`.
- Scheduled backups use a key file only, never a passphrase (`crates/hq-core/src/config/backup.rs:4-6`; daemon `tasks_periodic/backup.rs:44-54` `check`, `:103` `Secret::key_file`). Off by default.
- Android: the first run Restore step already restores a `.hqbak` with a passphrase or key file, by running `libhq.so restore ... --passphrase-file|--key-file` with a 0600 secret file, holding HQ stopped, and swapping the folder (`ui/firstrun/Restore.kt:15-18` `BackupSecret`, `:40-41` `RestoreLogic.args`, `:130` `Restore.run`, `:165` non zero exit, `:206` `swap`). Words: `FirstRunWords.USE_PASSPHRASE`/`USE_KEY_FILE` (`FirstRunWords.kt`), choice at `FirstRunScreens.kt:178-179`, view model `FirstRunViewModel.kt:237` `restore()`.
- Android Settings already reads the `backup:` block of `hqhome/config.yaml` (`ui/settings/BackupFacts.kt:78` `parseConfig`), looks in `filesDir/backups` by default (`SettingsViewModel.kt:583-591`) and shows a Backup card with Save a copy now, which writes an unencrypted notes zip through the system picker (`SettingsBackup.kt:133`, `BackupCopy.kt:50-101`). No code uses `ACTION_OPEN_DOCUMENT_TREE`.
- `docs/BACKUP.md:13-14`: "the Android build of this crate has not been run on a phone yet" (S2).

(Paths under `ui/` and `finance/` are relative to `apps/android/app/src/main/kotlin/example/hq/spike/`.)

## Spike results assumed (S2)

S2 ran on one phone on 2026-11-30 (`backup-on-phone-findings.md`): the first two rows and the restore time hold. The screen off row is still an assumption.

| Assumed | If different |
|---|---|
| `hq backup create`, `verify` and `restore` work in the Android build. | Blocked. Fix the failing call in `hq-backup` first (its own task), then resume. |
| Argon2id at 64 MiB, 3 passes takes under 3 s on a mid range phone and is not killed for memory. | Freeze `PHRASE_COST_V1` at 32 MiB, 3 passes, 1 lane before PR 1 merges. It can never change afterwards (it is part of the derivation), so this is decided from S2, not later. |
| The daemon's hourly backup check runs while `HubService` runs with the screen off. | The mirror also runs on app open and on boot, and the card says when the last backup ran (already shown by `BackupWords.card`). |
| Restore of a 300 MB vault finishes inside the existing 30 minute limit (`Restore.kt:122`). | Keep the limit; add a progress line; file a task for background reindex. |

## Design (shortest that meets "done when")

1. **A phrase is a key, not a passphrase.** `hq-backup` turns seven words from a fixed list into a 32 byte key with Argon2id under a fixed, versioned salt and fixed cost. The key is written as an ordinary key file. So scheduled backups, the archive format and every existing check stay exactly as they are: a phrase archive is a key file archive. Restore with the words derives the same key. No phrase is ever stored anywhere.
   - Seven words from the EFF short word list 1 (1,296 words, CC BY 3.0 US, attribution in `docs/BACKUP.md` and the source file header) gives 72 bits. A fixed salt is acceptable because the phrase is generated, never chosen: no precomputation over 2^72 Argon2id evaluations is feasible.
2. **Phone setup.** Settings, Backup, "Turn on backups": the app runs `libhq.so backup phrase --key-out <hqhome>/backup.key`, reads the seven words from the child's standard output through a pipe (never a file), shows them once, asks for two of them back, then writes the `backup:` block (dir `filesDir/backups`, key file, every 24 h, keep 7) and restarts HQ. The words are dropped from memory when the screen closes.
3. **A folder chosen with the system picker.** The person picks a folder (`ACTION_OPEN_DOCUMENT_TREE`, persisted permission). A small mirror copies each new archive from `filesDir/backups` into that folder and keeps the newest 7 there, deleting only names that match `hq-backup-*.hqbak`. It runs on HubService start, every hour while it runs, and when Settings opens.
4. **Second copy prompt.** After the first archive lands in the chosen folder, the Backup card asks once to save one more copy somewhere else (the existing `CreateDocument` picker, writing the newest archive).
5. **Restore on a fresh install.** The first run Restore step gains a third choice, "Use your backup words". It writes the words to the existing 0600 secret file and passes `--phrase-file`. A wrong phrase makes `hq restore` exit with code 3, and the app shows a catalogue sentence for it.

## New types and signatures

### Rust lane (PR 1)

`crates/hq-backup/src/phrase.rs` (new, under 200 lines plus tests), word list `crates/hq-backup/src/eff_short_wordlist_1.txt` (new, included with `include_str!`):

```rust
/// Seven words from the list. 7 * log2(1296) = 72.4 bits.
pub const PHRASE_WORDS: usize = 7;
/// Part of the derivation: never change. A new scheme gets a new version and salt.
const PHRASE_SALT_V1: &[u8; 16] = b"hq-backup-words1";
pub const PHRASE_COST_V1: Argon2Cost = Argon2Cost { memory_kib: 64 * 1024, passes: 3, lanes: 1 }; // or the S2 value

/// A fresh phrase: PHRASE_WORDS words joined by single spaces, from ring's SystemRandom
/// with rejection sampling (no modulo bias).
pub fn generate_phrase() -> Result<Zeroizing<String>>;
/// Lowercase, split on whitespace and '-', every word on the list, exactly PHRASE_WORDS.
/// Refused(...) names the position of the first word that is not on the list, never the word.
pub(crate) fn normalise(text: &str) -> Result<Zeroizing<String>>;
```

`crates/hq-backup/src/key.rs` additions:

```rust
impl Secret {
    /// The key a backup phrase stands for. Same Inner::Key as a key file, so it opens key file archives.
    pub fn from_phrase(text: &str) -> Result<Self>;
    /// Writes the phrase's key to `path` like generate_key_file (private, refuses to replace).
    pub fn write_phrase_key_file(phrase: &str, path: &Path) -> Result<()>;
}
```

`crates/hq-backup/src/lib.rs`: `mod phrase; pub use phrase::{PHRASE_WORDS, generate_phrase};`.

`crates/hq-cli/src/commands/backup.rs` (419 lines, stays well under the cap):

- `SecretArgs` gains `#[arg(long, value_name = "FILE")] pub phrase_file: Option<PathBuf>` ("a file whose first line is your backup words"); `secret()` counts it among the "name one" options and maps it to `Secret::from_phrase`.
- `BackupCommand::Phrase { #[arg(long, value_name = "FILE")] key_out: PathBuf }`: `generate_phrase`, `Secret::write_phrase_key_file`, then prints the words as the only line on standard output, and on standard error one line: "Write these words down. Nobody can recover them, not even the HQ authors."
- `restore`: on `BackupError::Decrypt` print the error and `std::process::exit(WRONG_SECRET_EXIT)` with `const WRONG_SECRET_EXIT: i32 = 3;` (documented in `docs/BACKUP.md`). All other errors keep exit 1.

### Android lane (PR 2)

- `ui/firstrun/Restore.kt`: `BackupSecret.Words(val text: String)`; `RestoreLogic.args(..., kind: SecretKind)` with `enum class SecretKind { Passphrase, KeyFile, Words }` replacing the `secretIsKeyFile: Boolean` (`:40-41`) so Words maps to `--phrase-file`; `RestoreLogic.WRONG_SECRET_EXIT = 3`; `fun failureFor(exit: Int, lastLines: List<String>): String` returns the `restore_wrong_words` catalogue text for 3 with a Words secret, `restore_wrong_secret` for 3 otherwise, else today's `reason(...)`. `Restore.run` (`:165`) calls it.
- `ui/firstrun/FirstRunViewModel.kt:237` `restore()`: a three way choice (`RestoreChoice { Words, Passphrase, KeyFile }`, replacing `useKeyFile`), Words first. Words need no 10 character check; the Rust side checks the list.
- `ui/settings/BackupPhrase.kt` (new): `object PhraseCheck { fun positions(random: java.util.Random): Pair<Int, Int>; fun matches(words: List<String>, pos: Int, typed: String): Boolean }` (two distinct positions in 0..6, comparison trimmed and lowercase) and `object BackupSetup { suspend fun makePhrase(context): List<String>?; fun configBlock(existing: String, dir: String, keyFile: String): String }`. `makePhrase` runs `libhq.so backup phrase --key-out` with `ProcessBuilder` and `RestoreLogic.env`, reading standard output with `inputStream`, never `redirectOutput(File)`. `configBlock` replaces or appends only the `backup:` block (like `ConfigYaml`, `ui/firstrun/KeyCheck.kt:87`), keeping `include_config: false`.
- `ui/settings/BackupMirror.kt` (new): `object BackupMirror { fun choose(context, tree: Uri); fun chosen(context): Uri?; fun run(context): MirrorResult; fun start(context) }`. `MirrorResult` is `NothingNew | Copied(name) | PlaceGone | PlaceFull`. Names are checked with `BackupNames.isBackupName` (Kotlin copy of `hq_backup::retention::is_backup_name`, `crates/hq-backup/src/retention.rs:42`, with a test against the same examples). `start` launches an hourly loop on `Dispatchers.IO` in a process scope, started once from `HubService.onStartCommand` (`apps/android/app/src/main/java/example/hq/spike/HubService.java:251`) after the foreground notification.
- `ui/settings/BackupFacts.kt` and `SettingsBackup.kt:133` `BackupCard`: new states from `BackupFacts` (`mirrorUri`, `mirroredNewest`, `secondCopyDone`): "Choose where backups go", "Backups go to <folder name>", "The backup folder cannot be reached", and the one time "Save a second copy somewhere else". New `BackupWords.Action` values `TurnOn`, `ChooseFolder`, `SecondCopy`.
- Strings: every new sentence goes in `apps/strings/en.yaml` (keys `bk_turn_on_*`, `bk_words_*`, `bk_mirror_*`, `bk_second_copy_*`, `restore_words_*`, `restore_wrong_words`, `restore_wrong_secret`), then `bun scripts/strings/build.ts`; generated files are never merged by hand. The words screen carries `bk_words_no_recovery`: "Nobody can recover these words if you lose them, not even the people who made HQ. Without them this backup cannot be opened."

## Done when, as named tests

| Done criterion | Test |
|---|---|
| A wrong phrase fails with a clear message | `hq-backup` `phrase::tests::a_wrong_phrase_is_decrypt_and_never_opens` (archive made with phrase A, `restore` with phrase B is `BackupError::Decrypt`, target untouched). `hq-cli` `backup::tests::a_wrong_secret_exits_with_code_3` (call the exit code mapping function, not the process). Android `RestoreLogicTest.wrongWordsShowTheCatalogueSentence` (`failureFor(3, ...)` with Words). |
| Restore with words works | `phrase::tests::the_words_open_what_their_key_file_sealed` (create with `write_phrase_key_file`, restore with `from_phrase`, files and database equal). `phrase::tests::case_spaces_and_hyphens_do_not_matter`. |
| Restore verified on a second physical phone | Manual, recorded in `docs/plans/backup-on-phone-findings.md` (S2 steps 9 and 10, rerun with WS10's build and the words path). `#[ignore]` test `hq-backup/tests/phone.rs::restore_on_a_phone` documenting the opt in command `HQ_PHONE_ARCHIVE=<file> HQ_PHONE_WORDS_FILE=<file> cargo test -p hq-backup --test phone -- --ignored`. |
| Docs say nobody can recover a lost phrase | `docs/BACKUP.md` new section "Backup words"; `hq-cli` `backup::tests::phrase_prints_the_no_recovery_line` (checks the standard error text); Android `BackupPhraseTest.theWordsScreenCarriesTheNoRecoveryLine` (the screen's string id list includes `bk_words_no_recovery`). |
| Phrase shown once, with a check it was written down | `BackupPhraseTest.twoDistinctPositionsAreAsked`, `aWrongWordDoesNotTurnBackupsOn`, `theWordsAreNotKeptAfterTheCheck` (the setup state holds no words after `confirm`). |
| Scheduled archive into a folder chosen with the picker | `BackupMirrorTest` (Robolectric, a fake `DocumentsProvider` or a temp tree): `copiesTheNewestArchiveOnce`, `keepsSevenAndDeletesOnlyBackupNames`, `aMissingFolderIsPlaceGoneAndDeletesNothingHere`. |
| Prompt for a second copy | `BackupFactsTest.secondCopyIsAskedOnceAfterTheFirstMirror`. |

## Security and privacy boundaries (each a test)

- **The phrase is never stored.** `BackupPhraseTest.makePhraseReadsAPipeNotAFile` (the `ProcessBuilder` built by `BackupSetup.command()` has no output file redirect; testable because the builder is made by a pure function). Rust `phrase::tests::write_phrase_key_file_writes_only_the_key` (file content is 64 hex characters, does not contain any word).
- **The key file stays outside the vault and out of the archive.** `BackupSetupTest.keyFileIsUnderHqhomeNotTheVault`; Rust `phrase::tests::a_key_file_beside_the_vault_is_not_archived` (existing behaviour, asserted for the phone layout `hqhome/backup.key`, `hqhome/.vault`).
- **No network.** `hq-backup` adds no dependency (the word list is a text file; Argon2 and ring are already there). Add `crates/hq-backup/tests/boundary.rs` modelled on `crates/hq-finance/tests/boundary.rs`, forbidding `hq-llm`, `hq-agent`, `hq-web`, `hq-relay`, `hq-bridge`, `reqwest`, `hyper`, `ureq`, `async-openai`.
- **The derivation never changes silently.** `phrase::tests::known_answer_v1`: a fixed phrase gives a fixed key (hex literal in the test). Changing salt, cost or list breaks it.
- **The word list is the published list.** `phrase::tests::list_has_1296_unique_lowercase_words` and its SHA-256 equals a constant.
- **The mirror deletes only backup names in the chosen folder.** `keepsSevenAndDeletesOnlyBackupNames` above, with a decoy `notes.txt` and `hq-backup-notes.md`.
- **Config never holds a secret.** `BackupSetupTest.configBlockNamesFilesOnly` (`include_config: false`, no word, no hex key in the text).

## Files by lane

- **Rust lane (PR 1):** `crates/hq-backup/src/{phrase.rs, eff_short_wordlist_1.txt, key.rs, lib.rs}`, `crates/hq-backup/tests/{boundary.rs, phone.rs}`, `crates/hq-cli/src/commands/backup.rs`, `docs/BACKUP.md` (section "Backup words", exit code 3, remove the "not run on a phone" line only after S2 passes), `changelog.d/backup-words.added.md`.
- **Android lane (PR 2):** `ui/firstrun/{Restore.kt, FirstRunViewModel.kt, FirstRunScreens.kt, FirstRunWords.kt}`, `ui/settings/{BackupPhrase.kt, BackupMirror.kt, BackupFacts.kt, SettingsBackup.kt, SettingsViewModel.kt}`, `apps/android/app/src/main/java/example/hq/spike/HubService.java` (one call to `BackupMirror.start`), `apps/strings/en.yaml` plus generated outputs, tests under `apps/android/app/src/test/kotlin/example/hq/spike/ui/{firstrun,settings}/`, `changelog.d/phone-backups.added.md`.
- **Web lane:** none.

## Build footprint

PR 1: `cargo check -p hq-backup -p hq-cli`, `cargo nextest run -p hq-backup -p hq-cli`, then the CI gates. No other crate changes. PR 2: Android unit tests and lint in CI (`./gradlew :app:testDebugUnitTest :app:lintDebug` if disk allows locally); `bun scripts/strings/build.ts`. No web build change beyond the strings generator output.

## Risks

- **Fixed salt.** Safe only because phrases are generated. `Secret::from_phrase` must never accept free text: `normalise` refuses anything not on the list, so a person cannot pick a weak phrase. Tested by `a_word_off_the_list_is_refused_by_position`.
- **Argon2 cost frozen forever.** Decided from S2 before merge (see table).
- **Losing the phone also loses the key file**, which is fine: the words recreate it. Losing the words and the phone loses the backups. Said plainly on screen and in docs.
- **SAF folder on removable storage disappears.** `PlaceGone` state, nothing deleted on the phone, archives keep accumulating in `filesDir/backups` only up to `keep`.
- **Restore lands at Start without a model key** (the key is sealed in the Android keystore, never in a backup). Today `FirstRunViewModel.kt:267` saves `Step.Start` after a restore. Default taken: after a restore, go to `Step.Model` when `KeyVault.hasModelKey` is false. WS3 later replaces this with its plan logic; whichever lands second rebases.
- **Phone storage.** Seven archives on the phone plus seven in the folder. `keep` stays 7; the card shows sizes (existing facts).

## Open questions (default taken)

1. Word list: EFF short list 1 with attribution, or a 2,048 word list? **Default: EFF short list 1**, short common words, licence allows redistribution with attribution.
2. Number of words: **7** (72 bits). Eight if S2 forces a lower Argon2 cost and the owner wants margin.
3. Keep existing passphrase and key file choices on the phone restore screen? **Default: yes**, below the words choice, for backups made on a computer.
4. Turn backups on during first run? **Default: no**, Settings only. WS3 may add a pack settable step later.
5. Encrypt the "Save a copy now" zip too? **Default: no**, out of scope; it stays as today.

## Explicitly not built

Cloud storage targets or any upload. Recovering a lost phrase. Changing the archive format or the passphrase path. Background reindex after restore. A backup step in first run. Changing "Save a copy now".
