**Change a helper sandbox from chat.** `config_edit` can now set `agent_host.sandbox.mode`,
`profile`, `hide_credentials`, `strict_paths` and `allow_domains`, so a phone's helper sandbox no
longer needs a cable and a hand edit of `config.yaml`. Every change still waits for the owner's
card, which shows the old and new value and warns in plain words when a change loosens what
helpers reach (a strong warning for `mode: none`). The old file is kept as a backup and put back
if the new one does not load, and the next helper launch uses the new sandbox with no restart;
helpers already running keep theirs until resumed.
