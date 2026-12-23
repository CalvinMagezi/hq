# The chat's step line for `host_fix` reads "Checked on a helper"

**Reason skipped:** the step words (`crates/hq-core/src/step_words.rs`) fall back to `helper_checked` for every `host_*` tool, so a restart or a stopped process reads "Checked on a helper" under the reply. The approval card says the right thing. A better line needs new catalogue keys and regenerated web and Android strings, and this slice stayed server side while several open branches were changing the app screens. `host_clean` has the same line.
**Date:** 2026-12-22
**Where:** `crates/hq-core/src/step_words.rs`, `apps/strings/en.yaml`
**Remove when:** `host_fix` and `host_clean` have their own step keys.
