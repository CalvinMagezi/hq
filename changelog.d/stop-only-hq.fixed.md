**`hq stop`, `hq restart` and `hq kill` end HQ and nothing else.** `hq stop` ended every program with a connection to HQ's port, your browser included, and every program whose command line held the words `hq start all`, such as a coding agent told to run it. It also cut HQ off after a fifth of a second. Now only HQ's own processes are ended, with up to ten seconds to finish a reply and close the database.

Where launchd or systemd runs HQ, `hq stop` and `hq restart` go through it, so HQ is not started again behind your back or started twice.
