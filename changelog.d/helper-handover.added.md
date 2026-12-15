**Work can move from one helper to the next without losing a line.** `harness_session_handover` saves a
packet on the task (where the branch stands, what is done, what is left, what not to try again),
commits uncommitted files as a safety commit, pushes when the next helper runs elsewhere, stops the
old session and starts the next on the same branch and the same pull request, then moves the chat and
the Watching list to it with one plain line. It works between two helpers on one computer, from your
computer to `hq-edge`, and back. A computer that drops off is handed over by itself only when its last
look was clean and pushed; with unpushed work the task waits for it to reconnect. A task is handed on
automatically at most twice an hour, helpers resting after a limit are never chosen, and the same error
on two different helpers stops the task for you to read.
