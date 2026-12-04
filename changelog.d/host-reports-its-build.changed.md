**`host_check` names the build a host runs.** It said `0.9.1` for every build of the release line, so a
host started before a fix looked the same as one started after it. It now reports the full build, such
as `0.9.1-main.789`, once the host is restarted on a build that has this change.
