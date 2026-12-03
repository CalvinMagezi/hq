---
audience: owner
order: 16
summary: "HQ on your phone says it has stopped and stays stopped: save your Vault first, then find out why and bring it back."
updated: 2026-12-03
---

# When HQ will not start

On an Android phone, HQ is a program inside the app. If it cannot stay up, the app opens but shows
"HQ has stopped". Nothing you wrote is lost: your Vault is on the phone and is not touched by a failed start.
This page is for when **Start HQ** does not help. If HQ only stops now and then, see
[When HQ stops in the background](KEEP_RUNNING.md).

## What the error means

The "HQ has stopped" sheet suggests that Android stopped HQ to save battery or memory. That is the usual cause,
but not the only one. If you tap **Start HQ** and it stops again within seconds, HQ is probably exiting with an
error of its own. The most common one is a settings file (`config.yaml`) that HQ can no longer read. An older
build could leave it that way after a model pick. HQ reads that file on every start, so it stops every time.

## Do this first, in this order

1. **Save a copy of my Vault.** On the "HQ has stopped" sheet, tap **Save a copy of my Vault**. It also
   appears by itself after HQ has closed twice while opening, and as the **Save Vault** shortcut when you
   press and hold the app icon. It works with HQ down. Choose where to save, keep the screen open until it
   says "Your Vault is saved", then move the file to a computer or a USB stick, because a copy left on the
   phone is lost with the phone. The copy holds your notes with their pictures and files, your tasks, chats
   and what HQ remembers, and anything waiting to send. It does not hold your keys, settings, sign-ins or
   paired devices, and it is not locked with a password, so keep the file private.
2. **Copy details.** On the same sheet, tap **Copy details**. It copies the last lines of HQ's log, with
   anything that looks like a key blanked out. If someone is helping you, send them that.
3. **Do not uninstall the app and do not clear its data.** Either one deletes your Vault from the phone.

## A settings file that will not load

A build that has config recovery repairs this itself. Every time HQ starts, in Active or in Standby, it
checks `config.yaml`:

- If the file loads, HQ keeps a copy of it as `config.yaml.bak-last-good`.
- If the file does not load, HQ replaces it with the newer of `config.yaml.bak-last-good` and
  `config.yaml.bak-model-switch` (the copy a model pick makes before it changes the file), as long as that
  copy loads. The unreadable file is kept as `config.yaml.bak-broken`, so nothing is thrown away.
- If neither copy loads, or neither exists, HQ leaves the file alone and still stops.

What to expect:

- Settings you changed after that copy was made are back to what they were. The only notice is an error line
  in HQ's log, so check your settings afterwards.
- The last good copy is made on a start that works. A phone that has never started on a build with recovery
  has no last good copy, and depends on the model-pick copy being there.
- A bad `HQ_` environment variable is not treated as a bad file, so it does not trigger a restore.
- Only starting HQ repairs the file. A one-off command such as `hq doctor` does not touch it.
- It covers `config.yaml` only. A damaged database or Vault is a different problem.

Once the repaired build is installed, HQ comes back on its next start without you doing anything.

## Install the new build over the app without losing anything

If the phone cannot update itself from **Settings**, then **Updates**, install the build from a computer.
You need the phone connected by USB with USB debugging on, and `adb` on the computer.

1. Download `agent-hq-android.apk` and `agent-hq-android.apk.sha256` from the latest release page of
   `<owner>/<repo>`, and check that the file matches its `.sha256`.
2. Run `adb install -r agent-hq-android.apk`.

`-r` means "replace the installed app and keep its data". It works because every build is signed with the
same key, which is also what makes Android refuse a build from anyone else. Your Vault stays where it is.
Open HQ afterwards and give it a minute.

If `adb` says `INSTALL_FAILED_UPDATE_INCOMPATIBLE`, the installed app was signed with a different key. Stop
there. Do not run `adb uninstall` to get past it: that wipes the app's data. Save a copy of your Vault first,
then ask whoever set up HQ. `INSTALL_FAILED_VERSION_DOWNGRADE` means the file is older than what is installed;
download a newer one.

## If it still will not start

Send the copied details and say whether you saved your Vault. The steps for repairing the settings file by
hand, which need the release signing key, are in the [disaster recovery runbook](runbooks/disaster-recovery.md).
