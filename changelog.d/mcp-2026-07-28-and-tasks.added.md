**An approved call now carries on by itself.** When a connected assistant asks to do something that
needs your yes, and it takes MCP tasks (Claude Code does, and claude.ai does in cloud sessions and its newer chats), HQ answers with a
task, runs the call once you allow it and hands the result back. You no longer have to tell it to
try again. Clients without tasks behave as before.

HQ's `/mcp` endpoint also speaks MCP 2026-07-28 now, beside the older versions, and its sign-in
redirect names HQ as the issuer (`iss`), which Claude Code checks. If a client breaks on the new
version, set `mcp_connector.older_protocol_only: true`.
