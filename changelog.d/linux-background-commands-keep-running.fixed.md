**On a Linux computer, a background command or helper is no longer stopped when the request that
started it ends.** Its sandbox was tied to a short-lived thread of the host, so HQ could say
"Failed, exit 1" within seconds while part of the command ran on where HQ could no longer see it.
