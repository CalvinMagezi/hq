# The backup words are typed at every take-over, not kept

**Reason skipped:** the design (`docs/plans/hub-follow-and-failover.md`, "Warm copy") has the seven
backup words typed once on the standby and kept in the Keystore, so a failover could open the copy
with no one at the phone. The app's key vault deliberately has no call that returns a sealed value
(`KeyVault`: "no call here ever returns a value"), so keeping the words means adding one, and that
is a change to the app's security boundary the owner should choose. Until then "Make this phone the
HQ" asks for the words and uses them once.
**Date:** 2026-12-21
**Where:** `apps/android` (`bridge/Takeover.kt`, `ui/pairing`), `SecretStore`
**Remove when:** the owner decides how the words are kept (a sealed value only the restore can read,
or typed each time), and an automatic take-over exists that needs them with nobody there.

Also open: the other phone turns its HQ down only once it hears from this one (within 2 minutes of
its bridge reaching this phone). Until then both send reminders, so the screen says to use this when
the other is off.
