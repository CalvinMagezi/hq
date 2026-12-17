**Queued work no longer stalls when every agent is spent.** When a freed pipeline slot could not be
refilled because no agent could take the next task (all spent, resting or full), nothing tried again
until some other slot happened to free. HQ now remembers the wait, says so once, and tries again by
itself at growing gaps (2, 5, 10, 20, then every 30 minutes) until a lane is usable, a quota window
resets, a rest ends or you add an agent. It gives up after a day or when the job card ends.
