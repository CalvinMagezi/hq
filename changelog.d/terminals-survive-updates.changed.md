**Terminals keep running through updates.** Updating HQ on a computer no longer ends what is running
in its terminals. The host takes the new build in place, so shells and coding agents carry on with their
screen and scrollback. This covers a host update from chat, the desktop app's update and the new
`hq host reload`. The first update to this version still restarts the host once. A crash or a forced
kill still ends terminals, and agents driven over ACP are stopped and resumed as before.
