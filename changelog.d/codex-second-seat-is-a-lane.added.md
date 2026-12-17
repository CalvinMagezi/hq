**A second Codex subscription is a lane of its own.** A profile that sets `CODEX_HOME` now has its own
allowance reading, its own place in the lane list, and is tried right after `codex` when HQ picks an
agent (so when one seat runs out the next takes the work). Claude profiles with `CLAUDE_CONFIG_DIR` can join
the same way with `auto_route: true`. `auto_route: false` on a profile keeps it for starts that name it. Each seat's login is
hidden from the other agents.
