# The phone's folder copy and Turn on backups have not run on a real phone

**Reason skipped:** the session that wrote them had no Android SDK and no phone. The copy logic runs on a plain JVM against a directory and against the real `hq` binary, and the Rust side runs in CI, but the document-folder adapter and the screens were compiled and run only by CI's unit tests.
**Date:** 2026-12-03
**Where:** `apps/android/app/src/main/kotlin/example/hq/spike/ui/settings/BackupMirror.kt` (`SafFolder`), `SettingsBackupSetup.kt`, `BackupSetupRunner.kt`
**Remove when:** one phone has turned backups on, picked a folder on a memory card and one on a cloud drive, and restored on a second phone from the copy and the words.

Not tried: whether a given provider lets the app rename a file (a provider that cannot is reported as "did not keep the copy whole" and nothing is kept), how a cloud drive reports file sizes right after a write (the size check trusts 0 and -1 as "not said"), the copy with the screen off and battery saver on, and a nearly full phone.

Known shortcuts:

- A copy cut short by a kill starts again from the first byte the next hour. A resumable copy needs provider support most folders lack.
- Low battery holds back the hourly copy, not the daily backup on the phone, which is small next to what else the phone does.
- The words cannot be changed from the phone. The app has no "turn off" either, so someone who lost them while still holding the phone has to take the `backup:` block out of the settings file and turn backups on again. A "new words" action is the next step if this turns out to matter.
