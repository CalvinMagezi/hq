**Agents are told to claim a task first, and notes follow only a real claim.** An agent that starts a
task without claiming it now gets a warning by default (`tasks.require_lease`, which you can set to
`off` or `enforce` from the chat). This covers every connection, key and helper, and HQ's own turns
that you did not start. It never covers you. A note is no longer tied to a task just because the
connection that saved it shares a name with whoever holds that task.
