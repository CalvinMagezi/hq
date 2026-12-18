# The HQ home screen keeps its words in its own strings.xml

**Reason skipped:** `apps/strings/en.yaml` exists so one sentence is written once for the phone app and the web. The home screen's words (mode names, panel lines, edit controls) are not shown anywhere else, and the generator writes only into `:app` and the web, so using it would mean a third output and a CI check for no shared sentence.
**Date:** 2026-12-19
**Where:** `apps/android/home/src/main/res/values/strings.xml`
**Remove when:** a sentence the launcher shows is also shown by the app or the web, or the launcher gets a second language.
