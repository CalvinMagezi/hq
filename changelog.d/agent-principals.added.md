**Each outside agent can have its own key.** `hq principal add codex-laptop` makes a key for one
agent (Codex, Gemini, a Claude chat), limited to the read or notes tool list. Its writes are named
after it in a note's history, and you can pause, resume or revoke it alone. Existing keys,
connector grants and session tokens are unchanged. See `docs/security/AGENT_PRINCIPALS.md`.
