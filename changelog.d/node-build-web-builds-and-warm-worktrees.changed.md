**Node helpers build web apps in a strict sandbox.** The `node-build` starter now also allows any
local port (Next.js Turbopack, Vite and Vitest workers; HQ's own and other protected ports stay
closed) and Google Fonts for `next/font/google`. Allowing it for a repository now really carries
the local ports, and a new helper in that repository starts with the access instead of asking and
restarting. A waiting access request says which answer to put first (`allow_repo` unless it is a
saved login), and a repository with no `.worktreeinclude` can take the host's
`default.worktreeinclude` from its HQ folder, so new worktrees start with `node_modules`.
