**One branch, one pull request for a team.** A helper that delegates parts of one feature can pass
`integrate: true` to `agent_delegate`. Each worker then starts on its own branch from the team's
integration branch (`hq/<team id>`), and when it calls `report_done` its finished commits are folded
into that branch as one commit. A conflict holds the report and names the files, so the worker
rebases and reports again. When the members are in, the delegator publishes the team's single pull
request with `harness_session_publish {team: true}`; a member cannot publish a branch of its own.
Needs the new host build for `worktree.integrate`; an older host leaves the work on the member's
branch and the report says it was not folded.
