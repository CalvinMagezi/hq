**HQ pushes a workflow change after your tap.** A helper's branch that changes
`.github/workflows/` used to stay on the computer, and you had to push it yourself. HQ now puts the
whole change on a card and pushes that commit when you allow it, each time. The computer's `gh`
login needs the `workflow` scope, and both HQ and the computer need this release.

**A replace ref can no longer hide files from the publish checks.** The checks now read the same
commits the push sends.
