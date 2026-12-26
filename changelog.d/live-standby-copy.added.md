**A second machine can keep a live copy of HQ.** Name it in `bridge.standbys` and it keeps the
vault and database current, a minute behind, sending only what changed. A computer also sets
`bridge.standby_of`; a phone keeps a copy of the HQ it is showing. `hq bridge standby` says how old
the copy is. The copy can be read on that machine, so only list machines you would trust with your
vault. Nothing takes over from it yet.
