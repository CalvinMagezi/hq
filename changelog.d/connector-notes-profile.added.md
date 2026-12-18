**A notes profile for cloud sessions and the Claude connector.** Besides Read only and Everything, a
key (`AGENTHQ_NOTES_API_KEY`) or a connected client can now be limited to reading the vault, adding
and editing notes, and working tasks. It cannot delete or move notes, change settings, run commands,
start helpers or send anything out, and a notes key cannot write into HQ's own folders. Nothing
changes for existing keys and connections, and the connector still preselects Read only. See
`docs/security/CONNECTOR_PROFILES.md`.
