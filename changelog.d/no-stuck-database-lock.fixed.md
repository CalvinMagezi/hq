**A half-finished write cannot lock the database.** A change that failed part way could leave its
lock held, and every later save then waited 30 seconds and failed until HQ restarted. Such a change
is now undone at once and the lock released.
