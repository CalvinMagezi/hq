**A helper can report back without waiting for you.** A helper that reaches HQ through an ACP
connection (Antigravity, Cursor, Pi) stopped at an "MCP Tool hq_discover" dialog before it could say it
was done. HQ now answers calls to its own session tools (`hq_discover`, and `hq_call` of the report,
task, message and scoped context tools) itself, under every policy including none. Publishing a
branch, requesting a merge and starting more helpers still ask you. A call to any other server, or one
that does not show which tool it forwards, still asks too.
