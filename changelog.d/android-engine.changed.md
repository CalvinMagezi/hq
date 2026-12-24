**On Android, an update to HQ itself can leave the app open.** A small "HQ engine" package can carry `hq`
and the web screens, so updating it restarts only `hq`. The launcher and keyboard can now install their own
updates while the screen is off. If a new engine misbehaves, the app goes back to its own copy of `hq`.
