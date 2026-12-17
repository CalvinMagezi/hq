**Helpers on a granted repository are reviewed and published without a job card.** A driven builder on an
`hq/*` branch of a repository you granted now gets its independent review, its fix rounds and its pull
request by itself, whether or not a job card is open: when it calls `report_done`, or when it exits with
everything committed. An exit with uncommitted work or no new commit is parked with a plain message instead
of being reviewed. A review a helper filed outside the pipeline is matched to the builder it reviewed and
settled the same way, or woken into the chat once with its verdict when nothing grants the repository. A push
that waits for your approval, a paused helper, a host login or a passing network fault is tried again on a
growing delay (you hear once if it needs you) instead of parking the task for good, and the pull request
watch now reads CI on the computer the work was done on. Merging still always asks you.
