**Browser control no longer goes missing after a login or an update.** The host behind the desktop app's
terminals could take the connection to Chrome before HQ's own host did, and HQ then said Chrome was not
running until something restarted. Only HQ's own host takes it now, and it waits for a host that is on
its way out instead of giving up.
