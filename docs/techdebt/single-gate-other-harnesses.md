# Single gate for the other terminal agents

`agent_host.single_gate` turns off the agent's own permission prompts and inner sandbox when HQ's
sandbox and the helper's own worktree are the gate. Only Codex needs it today: Claude Code,
Antigravity, Copilot and Cursor already start in an auto-approve form.

Left out because the flag is not verified on a real install: Qwen, OpenCode, Kimi and Pi. Each has
its own way to skip approvals (a flag or a config key). Add one to `launch::with_single_gate` once
the flag is checked against the installed CLI, with a test next to
`codex_in_hq_sandbox_and_own_worktree_starts_with_one_gate`.

Not tested on a real Mac: a Codex helper started with `-a never -s danger-full-access` inside the
Seatbelt wall.
