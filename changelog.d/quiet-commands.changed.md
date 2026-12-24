**Commands print their answer and nothing else.** `hq search`, `hq vault`, `hq bridge peers` and the rest no longer show log lines such as "database opened" above it, and warnings go to standard error. Colours are left out when the output is a file or a pipe, or `NO_COLOR` is set.

`hq ps` lists the bridge, and `hq logs` finds the logs of the daemon, the host, the bridge and the web app where they are written (`hq logs bridge`, `hq logs all`). `hq logs --errors` shows the errors in them.

`hq --help` says what each command does in one short line, and ends with the few you need every day.
