---
audience: owner
order: 25
summary: "Update HQ on your phone, a computer or a server, and what to do before you do."
updated: 2026-12-26
---

# Update HQ

Each way of running HQ updates in its own way. Your Vault and settings are never touched by an update.

## On an Android phone

HQ updates itself. It downloads a new version on Wi-Fi or mobile data (about 70 MB, not while roaming), and installs it once you have been out of the app for 10 minutes and nothing is running, at most once in 6 hours. Turn that off with the switch in **Settings**, **Updates**.

To update by hand, or when HQ tells you instead (with the switch off, or while roaming):

1. Open **Settings**, then **Updates**, or tap the dot on the gear. The page shows the version on your phone, the new version, how big the download is, and what is new.
2. Tap **Update**, then confirm if Android asks. HQ checks the download first. If you are on mobile data it asks before it uses any.

To look for one yourself, open **Settings**, then **Updates**, and tap **Check for updates**. Before a big change it is wise to **Save a copy of my Vault**, which the update card offers. [Backup and restore](BACKUP.md) covers backups from a computer.

## On a computer

Run `hq update --apply`.

To update the HQ host on a computer from HQ on another device, for example your MacBook from your phone, ask HQ in the chat: "update the host on my MacBook". HQ looks first, shows one card with the computer and the version change, and the host pulls and checks the release itself. If the new build does not come up, the host puts the old one back. See "Updating a host from chat" in [the agent host](AGENT_HOST.md).

## On a server

A server updates itself from signed releases and rolls back if a check fails. See [How HQ updates](UPDATE_SYSTEM.md) for the schedule, how to pause it and how to block a version.

## If an update is withdrawn

Sometimes a release is pulled after it ships. HQ says so in a notification: open HQ to see what to do.
