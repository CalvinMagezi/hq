# The Screen page's phone steps have not run against a real phone

**Reason skipped:** no Android device in the build environment. The `adb` side is tested with a stand-in that answers
as `adb` does. The same `adb` commands typed by hand did work on a real Android phone running its own host.
**Date:** 2026-12-28
**Where:** `crates/hq-host/src/screen_phone_pair.rs`, `apps/hq-web/src/components/screen/AddPhone.tsx`
**Remove when:** a phone has been added from the Screen page, restored after a restart with **Restore phone**, locked
with **Lock** and found still locked, and still shows after its Wi-Fi was turned off.

Also open:

- Restore needs the owner to turn Wireless debugging on first. The HQ app could do that at boot (it can be given
  `WRITE_SECURE_SETTINGS`), which would also let the host restore by itself.
- A phone paired from another computer keeps its Wireless debugging port, which `adb` forgets when its server
  restarts.
- The list of apps HQ stays out of is words and names in a package name, so a money app it has never heard of is open
  until the owner adds it. Turning it round (HQ only in apps the owner allowed) would close that, at the cost of
  asking about every new app.
