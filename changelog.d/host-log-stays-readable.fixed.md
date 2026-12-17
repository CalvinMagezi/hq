**The desktop app's host logs stay readable.** The log sheet shows the last 200 lines, and a Mac's
`host.log` was mostly one line repeated every 25 seconds (a request from the app's own event poll),
plus the same "using gh from PATH" warning a thousand times. The gate now writes a key's accepted
requests once per ten minutes, that warning once per run, and the app sets a log over 4 MB aside as
`host.log.1` (and `terminals-host.log.1`) when it starts the program again.
