**`hq suite prune` clears old dashboard snapshots and exact duplicate uploads.** Scheduled dashboard
snapshots and uploads piled up with nothing to retire them. The command reports first and changes
nothing unless you add `--apply`. It keeps the newest 7 snapshots of each dashboard listed in
`suite.dashboard_refresh.notes`, never touches a file younger than 7 days, and removes a duplicate
upload only when its bytes are identical to a copy that stays and no note or chat message mentions
it. Files move to `_trash/<day>/` (kept 30 days) and every move is written to
`_data/suite/prune-log.jsonl`. Old chats, notes and anything else are never looked at.
