# The updater's units have never run under a real systemd

**Reason skipped:** the end-to-end rehearsal (`scripts/ci/update-e2e.sh`) runs on a hosted runner and in containers, where `systemctl` is a shim that starts a small `/health` server. A real service manager needs a virtual machine, which a pull request check should not boot.
**Date:** 2026-12-18
**Where:** `deploy/update/hq-update.service`, `deploy/update/hq-update.timer`, `deploy/hq.service`, `scripts/ci/update-e2e.sh`
**Remove when:** the update has run once on a real systemd host from a published release and the result is written here, or a VM job runs the same rehearsal with the real `systemctl`.

What is proven: `systemd-analyze verify` is clean on the installed units, and every command the units run (`hq-updater`, `hq update --apply`, `hq update-db`, `systemctl restart hq`) was run by hand and by the script against real signed releases, as root, with `setpriv` dropping to the hq user.

What is not: the effect of `ProtectSystem=strict`, `ReadWritePaths`, `CapabilityBoundingSet`, `NoNewPrivileges` and `PrivateTmp` on the updater unit. A path the updater needs and the unit does not list would only show up as a failed update on a real host. The first time one runs, read `journalctl -u hq-update.service`.
