# Adding a phone with no cable has not run against a real phone

**Reason skipped:** no Android device in the build environment. The `adb` side is tested with a stand-in that answers
as `adb` does.
**Date:** 2026-12-28
**Where:** `crates/hq-host/src/screen_phone_pair.rs`, `apps/hq-web/src/components/screen/AddPhone.tsx`
**Remove when:** a phone has been added from the Screen page, both by itself and from another computer, and still shows
after its Wi-Fi was turned off.

Also open:

- After a restart the owner types the new address again. The HQ app could turn Wireless debugging back on at boot
  (it can be given `WRITE_SECURE_SETTINGS`) and the host could find the port by itself.
- A phone paired from another computer keeps its Wireless debugging port, which `adb` forgets when its server
  restarts.
