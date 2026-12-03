**Git works again for a helper in a repository your git identity file applies to.** If your
`~/.gitconfig` pulls in another file (`[includeIf "gitdir:~/work/"] path = ~/.gitconfig-work`), a helper in
the strict sandbox could not read it and every git command failed with a permission error. The host now
reads your own git configuration files and opens read-only exactly the files they name, one level deep. A
file in a login folder, in HQ's own folder or outside your home is never opened this way.
