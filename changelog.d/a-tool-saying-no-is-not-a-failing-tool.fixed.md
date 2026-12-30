**HQ no longer counts a tool saying no as the tool failing.** A claim someone else holds, a change
made meanwhile or a missing argument is not a fault, so the self-watch stops reporting `task_update`
and `brief` for them, and when a tool does fail it now says why. A chat that claimed a task can
update it without sending the claim's token back, arguments a model puts under the wrong name still
arrive, and a search no longer fails because something else is writing its index.
