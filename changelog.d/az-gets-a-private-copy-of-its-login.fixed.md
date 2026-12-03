**`az` works for a helper that was given your Azure login.** A read-only `~/.azure` is not enough: `az`
writes its own state on every start and crashed with a permission error. Under the strict sandbox the host
now gives the helper a private copy of the folder inside its own worktree (mode 0700, ignored by git,
without logs or command history, removed when the session ends) and sets `AZURE_CONFIG_DIR` to it. The real
folder stays hidden, so a helper cannot change your default subscription or your saved tokens.
