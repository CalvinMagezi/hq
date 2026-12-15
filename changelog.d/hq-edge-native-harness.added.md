**HQ can code a GitHub change by itself, as a helper you can watch.** Start a helper with
`harness: "hq-edge"` on the local computer and HQ clones the repository, edits it with one
coding loop that cannot run commands, opens a pull request, waits for CI and fixes a failing
run up to three times. Only the editing and fixing steps use the model; cloning, publishing and
reading CI cost nothing. It shows up in the helper list and status like any other helper, you
can steer it with a message, and stopping it hands the task back. When it gives up, the task
says exactly what failed and what it spent.
