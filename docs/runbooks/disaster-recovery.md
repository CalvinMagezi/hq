# Disaster recovery: HQ will not start

## Find the reason
On a phone, tap the "HQ has stopped" line, then **Copy details**. It holds the end of `hq.log`.
On a server, read the service log.

Do not uninstall the app or clear its data. Both destroy the vault.

## A config that no longer loads
`hq start` and `hq web` restore the newer usable copy of `config.yaml.bak-last-good`
(the last file a server start accepted) or `config.yaml.bak-model-switch`. The unreadable file is kept as `config.yaml.bak-broken`.
Settings changed since that copy was made are lost, and the only notice is an error in the log.

Every write HQ makes to `config.yaml` first checks that the new text loads, writes it beside the file and
renames it into place, and keeps the file it replaced as `config.yaml.bak-prev` and the new one as
`config.yaml.bak-last-good`. A write that would not load is refused and the file is left as it was.

## Last resort on a phone: editing the app's files
A release APK refuses `run-as`. Whoever holds the release signing key can do this:

1. `adb pull` the installed `base.apk` and keep it.
2. `apktool d -s`, then `apktool b --debuggable`, `zipalign`, and `apksigner sign` with the release key.
3. `adb install -r` the result. Same signer, so data stays.
4. Back up first: `adb exec-out run-as <package> tar -cf - -C files hqhome mode backup.key backups`.
   The archive holds secrets; keep it private.
5. Repair the file, then check HQ starts.
6. `adb install -r` the saved original. Never leave the debuggable build installed.

## Known gaps
- The phone cannot show or repair its settings file from the app, and safe mode does not open for this failure.
- The "HQ has stopped" sheet blames battery or memory even when `hq` exited with an error.
- The paired-device bridge also needs a loadable config, so no remote repair is possible.
- Backups kept on the phone are lost with the phone. Copy them to a second machine on a schedule.
- Recovery covers `config.yaml` only, not a damaged database or vault.
