**An agent with its own key can no longer add a note to your People, Finances or Family folders by
the short way.** Those folders are read only for such a key. `vault_write_note` was refused there, but
`vault_note`, which names a folder and not a path, was not looked at, so it could still file a new note.
