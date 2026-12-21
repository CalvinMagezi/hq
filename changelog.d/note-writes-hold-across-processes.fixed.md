**Two programs writing the same note no longer erase each other.** The note lock now also holds
between processes (the daemon, the `hq` command, a helper's tool): each takes a lock file under
`_data/locks/` around its read, change and write of a note, so two appends to one note both land.
If a lock is stuck for five seconds the writer carries on without it and logs that, so a wedged
program can never freeze HQ.
