# A release does not attach the source of the GPL transcriber

**Reason skipped:** the release publishes built files only, and the source is public in two places.
**Date:** 2026-12-29
**Where:** `.github/workflows/release.yml`, `apps/scribe/fetch-tinyasr.sh`

The APK carries `hq-scribe` (GPL-3.0). Its source is `apps/scribe` here plus tinyasr at the pinned
commit upstream. If upstream goes away, nobody can rebuild what was shipped. The fix is to attach a
source archive with `vendor/tinyasr/src` to each release.
