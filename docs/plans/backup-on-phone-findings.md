# S2: do backup and restore work in the Android build?

> Measured 2026-11-30 on one handset. Numbers are from a single phone while it charged; check them again on slower hardware before relying on them.

## Answer

Yes. `keygen`, `create`, `verify` and `restore` all work inside the Android app sandbox. Creating a backup of a 221 MB vault took 35 to 42 seconds and restoring it about 25 seconds. Argon2id at 64 MiB, 3 passes costs between about 0.5 and 0.8 seconds, so `PHRASE_COST_V1` stays at 64 MiB, 3 passes, 1 lane.

## What was tried

- Handset: Android 13, security patch 2025-03, mid range, arm64, 6 GB RAM, vendor skin A. Battery saver off, charging.
- Binary: `libhq.so` from the installed release build `0.9.1-main.707`, SHA-256 `4e139764cb9f470d84a34b19c3ef6cdd612839a655e2e54246318e27b7ffb5f5`.
- Harness: a separate throwaway debuggable app, installed beside HQ, that runs the binary as a child of its own process. The process ran in the `untrusted_app` SELinux domain with seccomp filtering on, in the foreground. The installed HQ and its data were not touched.
- Vault: 2,000 synthetic notes of 1 to 20 KB, 150 files of random bytes of 200 KB to 2 MB standing in for images, 200 tasks, a 28 MB database. 221 MB on disk. A restore reports 2,157 files, 216.3 MB.

## What happened

| Measure | Result |
|---|---|
| `keygen` | Works, file mode `-rw-------` |
| Create with a key file, with the verify pass (4 runs) | 35.1, 39.1, 39.1, 40.7 s |
| Create with a passphrase, with the verify pass (4 runs) | 35.9, 39.6, 40.7, 41.7 s |
| Create with `--no-verify`, key file (3 runs) | 28.6, 32.1, 33.3 s |
| Create with `--no-verify`, passphrase (3 runs) | 31.8, 32.9, 33.5 s |
| Archive size | 186 MB |
| Peak memory (`VmHWM`), create | 33 to 35 MB with a key file, 93 to 97 MB with a passphrase |
| Verify | 6.2 s with a key file, 6.6 s with a passphrase |
| Restore, including reindex | 26.0 s with a key file, 24.9 s with a passphrase; peak 68 MB and 91 MB |
| After restore | 2,000 notes and 150 files present, one file compared byte for byte, search returns the expected notes |
| Wrong passphrase (5 runs) | 0.80 to 0.82 s, "Error: the passphrase or key is wrong, or the backup was changed or damaged" |
| Archive cut to 1,000,000 bytes | "Error: the backup is damaged: the backup ends before it should"; no target folder left |
| Restore killed with `kill -9` after 1 s | No target folder. A hidden `.hq-restore-<hex>` folder stayed beside it with 36 files, 34 MB, of the unpacked vault. A second restore into the same target worked and left that folder in place |
| Battery and temperature over the main run (about 10 minutes) | 12% to 15% while charging, 35.2 C to 36.7 C |

The Argon2id figure is read from two things: passphrase runs took 0.2 to 3.1 s longer than the matching key file runs (most pairs 0.4 to 1.0 s, the 3.1 s pair is run to run noise), and a wrong passphrase fails after about 0.8 s including process start (about 0.14 s). It was not timed on its own.

## What it means for WS10

- Create and restore are well inside 2 minutes and the key derivation is far under 3 seconds, so WS10 goes ahead as planned with the stock cost.
- 64 MiB did not get the process killed on a 6 GB phone. A phone with less memory has not been tried.
- The interrupted restore leftover is plain text in app private storage. `hq-backup` removes such folders only when a later restore runs more than a day afterwards (`crates/hq-backup/src/archive.rs`, `sweep_stale`). On a phone that may never happen, so the Android restore should clear `.hq-restore-*` in its home folder while it holds HQ stopped.
- The wrong passphrase message is the expected one.

## Not measured

- Scheduled backups with the screen off or with battery saver on. The harness is not `HubService`, and a second HQ on the live phone would have clashed with the first.
- Restore through the app's Restore screen, and restore onto a second physical phone.
- A nearly full phone.
- An Android 14 handset.
