**A helper gets the notes its task names.** A helper started after the chat read outside text had only the
task's stored text, and `context_read` opened nothing because no task was ever marked readable, so it
reported itself blocked on a note that sat in the vault. The notes the task's own text names (a
`[[link]]` or a `.md` name or path, at most four, 12,000 characters each) now come in its brief as
reference material, and the task becomes readable through `context_read` for exactly those notes unless
it already had a scope.
