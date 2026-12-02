**An idle HQ writes far less to the phone's storage.** The daemon rewrote its status note and its
metrics file every 5 seconds, about 140 KB a minute with nothing happening, and the status note sits
in the vault, so the note watcher indexed it again each time. Both are now written at start and then
once a minute, which saves flash wear and battery on a cheap phone.
