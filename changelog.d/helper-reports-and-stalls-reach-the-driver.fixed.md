**A helper that says it is stuck, or stops moving, is now heard.** `report_blocked` used to mark the
task and tell nobody until the helper's turn ended. It now wakes the chat that drives the helper, messages
the session that delegated it, or files one inbox item when nobody answers for it. HQ also notices a
helper whose screen has not changed for `agent_host.stall_minutes` (default 10, 0 turns it off) while it
is neither at a prompt it can read nor finished, such as a prompt it does not know or a command that
hung, and tells the same people once.
