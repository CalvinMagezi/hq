Stopping a helper no longer deletes finished files that git ignores. A file it left in an ignored
folder such as `exports/` or `data/` went with its worktree, and nothing said so. HQ now keeps the
worktree and names the files. What a build or an install makes again (`target/`, `node_modules/`,
`dist/`) still goes, and giving disk space back leaves such a worktree alone too.
