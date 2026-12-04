**Helpers do all they can before they report blocked, and ask for a saved login first.** The helper guide
now says an `az` or `gh` failing for lack of a login is expected until the helper asks with
`sandbox_request`, which puts the approval card in front of you, and that a gate holds up one step, not
the task: a read-only audit or a diff review is done before anything is reported blocked. HQ's driver
checks a blocked report for unfinished work and sends routine follow-ups itself instead of asking you.
