**Every device on HQ's private network gets a preshared key.** `hq net peer add` makes one unless you
pass `--no-psk`, `hq net peer list` and `hq net status` name the devices without one, and
`hq net peer secure <label>` gives a key to a device that is already there.
