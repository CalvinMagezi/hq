# Approval rules cover one push shape and four local git kinds, with no web list and no sync

**Reason skipped:** the first slice (W4a of `docs/plans/unattended-work.md`) takes the narrowest set that can be made safe: `git push origin <branch>`, whose project and destination HQ can read from the computer. Every other shape would need its own allow-list entry, destination and test.
**Date:** 2026-12-12
**Where:** `crates/hq-tools/src/host_run/rule.rs`, `crates/hq-agent/src/governance/approval_rules.rs`, `crates/hq-db/src/approval_rules.rs`, `apps/hq-web/src/components/chat/ChatApprovals.tsx`
**Remove when:** a second shape (a pull request, a sent message, an office edit), the web app's list of rules and the sync between the owner's devices (W4b) are built, or W4 is dropped.

What is left out (the four local git kinds `git add`, `git commit`, `git fetch` and `git switch` in one folder now earn a rule too, with a week-one review: `docs/security/APPROVAL_RULES.md`):

- Other tools: `google_workspace`, remote MCP tools, `office_file`, calendar changes and the rest have no clear shape and destination yet, so none offers a rule.
- A pull request or a sent message would need the recipient or repository read from the computer or the account, not from the call.
- The rules list is `hq rules`, `GET /api/approval-rules` and Android's Settings, Access page; the web app does not show it. The Android approval card offers "always allow this here"; the notification buttons never do, because a lock-screen button shows neither the destination nor the note.
- No sync (W4b). Rows are keyed by repository and a removed rule keeps its row with `removed_at`, so a sync can let removal win.
- Project and destination repository are the same because `origin` is the only remote a rule covers.
- A rule only applies on the owner's own web chat turns; Telegram and Discord cards do not offer it and their answers do not count toward one (a decline there does remove a rule).
