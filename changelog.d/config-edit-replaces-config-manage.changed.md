**One settings tool over MCP.** Claude Code and the Claude connector now change HQ's settings through
`config_edit`, the same tool the chat uses: a short list of safe keys, one approval card that shows the
exact change, a backup and a check that the new file loads. `config_manage`, which could set any
top-level key without asking, is gone; a client that still calls it is told to use `config_edit`. A
client holding the full API key can read the settings but not change them; ask in the chat or through
the connector, or edit the config file.
