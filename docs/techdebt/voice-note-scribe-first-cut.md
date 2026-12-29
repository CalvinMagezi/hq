# Writing out recordings on the phone has not been run on a phone

**Reason skipped:** built in a cloud session with no device and no MediaCodec.
**Date:** 2026-12-29
**Where:** `apps/android/app/src/main/kotlin/example/hq/spike/scribe/`, `apps/scribe`

To check on the phone: share a WhatsApp voice note (Opus) and a phone recorder file (m4a), see that
the words are right, how long a five minute one takes, and that the app is not killed for memory.
`AudioDecoder` has no test at all.

Also left for later:

- Writing out stops if the share sheet is closed. A long recording would need a background job.
- HQ's own names are not passed as `--hint`, so it may spell them wrong.
- There is no switch to delete the voice note model (about 39 MB) short of clearing app data.
