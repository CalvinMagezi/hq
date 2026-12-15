# Nothing calls the automatic handover yet

`harness_session_handover` (manual) and `handover::live::supervisor_command` (the internal command
the automatic triggers use) exist and are tested, but the session supervisor does not call them: no
sweep notices a stalled or failed lane, or a computer that dropped off, and raises a handover. The
last-clean-look heartbeat (`session_heartbeats`) is only written when a handover reads the checkout
(`Live::inspect`), so a sudden disconnect hands over by itself only if a handover look happened
earlier. Wiring the supervisor to write a heartbeat on every sweep and to call `supervisor_command`
on a stall, a lane failure that `failover` declined (work already done) and a host unreachable past
`DEFAULT_GRACE_SECS` is the next step. Remove this note when it lands.

Also not covered by a test that touches real git: `Live::wip_commit` (runs `git add -A` and
`git commit --no-verify` in the worktree, this computer only) and `resume_branch` in
`github/edge.rs`.
