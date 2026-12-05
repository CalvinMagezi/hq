**A helper's finished turn says what actually changed.** The task comment and the helper's status now
list the files, line counts and commits that git shows in its folder for that turn, instead of only the
files the helper said it edited. It also says when the helper claimed an edit git does not show, when files
changed without an edit report (a shell command or a generator), and when a helper that owns paths in a shared
folder changed something outside them. A folder that is not a git repository keeps the helper's own list.
