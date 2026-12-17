**A merged pull request now completes its slice and starts the next one.** HQ's pipeline used to
stop at "ready for review": nothing noticed the merge, so an initiative with several slices stalled
after the first. HQ now reads the pull request's state through your computer's own login every few
minutes, completes the task when it was merged (however it was merged), and starts the next ready
slice under the active job card with the usual caps. Without a job card it only says what is ready.
When the last slice completes it says so once. No ping.
