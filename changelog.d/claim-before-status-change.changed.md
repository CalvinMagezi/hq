**Agents need the claim for any change of status, not only to start.** With `tasks.require_lease` at
`warn` (the default) an agent that blocks, hands over or finishes a task it does not hold is told
who holds it, or how to claim it and what else is free. At `enforce` the change is refused. A small
job already done takes one call: `task_release` with the task's id and no lease. You are never held
to any of this.
