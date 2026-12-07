# The Copilot one-tap sign-in was never run against real GitHub, an organization seat or a phone

**Reason skipped:** the cloud session that built it had no GitHub sign-in, no organization with single sign-on or a policy that blocks Copilot, no `name.ghe.com` tenant and no Android toolchain. It is tested against a mock GitHub, and the Android code is compiled only by CI.
**Date:** 2026-12-07
**Where:** `crates/hq-llm/src/copilot_signin/`, `crates/hq-tools/src/model_control/link.rs`, `crates/hq-cli/src/commands/bridge_copilot.rs`, `apps/android/app/src/main/kotlin/example/hq/spike/ui/firstrun/CopilotStep.kt`
**Remove when:** the owner has signed in once from the phone and once from a computer with a real organization seat, and the status codes, `X-GitHub-SSO` header and body text each failure matches are confirmed or corrected from what GitHub sent.

Other shortcuts left on purpose:

- The sign-in uses the first-party Copilot app's client id and the internal token exchange. It is unofficial and can change; `hq copilot link` through `gh` stays the documented route.
- Linking Copilot on an install whose only backend was a legacy key makes Copilot the primary. The old primary stays as the first fallback only when it is a declared backend.
- A sign-in that is being sealed when its screen closes leaves the bridge running until the next time it is stopped.
