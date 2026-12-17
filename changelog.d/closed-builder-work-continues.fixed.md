**A helper that was closed with its work committed no longer stalls.** When the chat stopped a
finished helper before HQ's pipeline had seen it, the commit sat on its branch with no review, no
push and no pull request until you asked. HQ now finds such work by itself (a closed helper on an
`hq/*` branch of a repository you granted, a commit no remote holds, no pull request on its task),
starts the independent review, and publishes the branch from a worktree made again when the
helper's own was removed. The reviewer is also told what the helper said it could not verify.
