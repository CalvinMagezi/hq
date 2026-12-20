# Team roles and templates: slice one covers delegation, not the other starts

**Reason skipped:** workstream T8 lands the role catalogue, `agent_delegate { role }`, the three templates and the formation gate first, because the team screens (T9) and the evaluation (T12) read them. The rest needs the pipeline and the in-process runner changed, which a role does not have to wait for.
**Date:** 2026-12-19
**Where:** `crates/hq-tools/src/roles/`, `crates/hq-tools/src/a2a/role.rs`, `crates/hq-tools/src/a2a/team_template.rs`
**Remove when:** the items below are built or dropped on purpose.

- Only `agent_delegate` takes a role. `harness_session_spawn` called from inside a session, `spawn_subagents` (in-process, still typed by `SubagentType`), the pipeline reviewer and fixer, review helpers and stack specialists do not. `roles::for_subagent_type`, `for_purpose`, `for_vertical` and `for_policy` map the old vocabularies onto role names and are tested, but nothing reads the mapping yet.
- `AgentDefinition.preferred_harness`, `preferred_model` and `fallback_chain` are still read by nothing. A role's `lanes` and `models` replace them; the old files under `Agents/<vertical>/` are not turned into roles.
- A role's lanes only pick the first agent the team may start. The quota plan still decides when that lane is full, and `harness: "auto"` ignores the role's lanes.
- No tool profile: a role does not limit which HQ tools its helper may call, because the session allowlist is the same for every helper. A read-only role is enforced by refusing `owns` and a `code` purpose and by its command policy, not by taking tools away.
- The role's policy may not be wider than the delegator's. A read-only role that does not fit falls back to `verifier` (no commands) and says so; a role that writes under a narrower lead is refused with the policy error, which does not name the role.
- The `reviewer` role runs under `reader`, not the `reviewer` policy, so it cannot `git checkout --detach` or push; a builder lead could not start the wider policy. HQ provides its worktree.
- `Agents/` is outside `Notebooks/`, so role and template files do not show in the notes list or search on the phone. They are read from disk; the owner edits them in a file editor or asks HQ to write one. `team_template` returns the built-in text, but nothing writes it out as a file to edit.
- The formation gate is rules over the parts a lead lists. It does not read the task, so a lead that lists one lump as three parts passes it. T12 has to show whether a template beats one helper before any is the default.
- Job cards are not yet a charter preset (finding 46). Both tables and tools remain.
- A template does not start anything. The lead still writes `plan.md` and delegates each part itself.
