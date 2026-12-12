**One yes up front for a long job.** Ask HQ to "build me X and tell me when it is done" and it can
now ask once, on a job card that shows the computer, the folder, the one repository and branch the
job may publish to, a time limit and how many helpers it may start. Helpers started under the card
work in a git worktree of the folder, in the strict sandbox (no logins, none of the repository's
ignored files such as `.env`, package registries as the only extra network), install, test and commit
without asking, and push to the card's one branch with no further yes. The card says plainly that a
registry could also be sent data. Everything else still asks. A card is made only in a chat that has
not yet read anything from outside, lasts across the turns of that chat, and only you can approve
one. Stop everything ends every card.
