**Personal details are stopped before they reach a public repository.** HQ pushes with git hooks off, and until
now it looked only for keys, and only in files. It now also reads commit messages, and for a public repository
it refuses a word from your private list (`~/.config/agent-hq/denylist`), your home folder or Mac's name, and a
real email address as the author. Its own pull request tool, which checked nothing before it pushed, has the
same checks. Private repositories keep their own names.
