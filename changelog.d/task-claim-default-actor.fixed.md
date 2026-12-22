**Claiming a task no longer needs your name when HQ knows your session.** `task_claim`, `task_next`
and `task_pickup` take the actor from the session the runtime identified when `actor` is left out,
so a model that forgets the name is not refused. Two sessions still get separate leases, and a
shared key alone still has to name itself.
