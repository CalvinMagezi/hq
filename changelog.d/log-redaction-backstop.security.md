**Logs strip anything shaped like a key.** Every log line HQ prints now passes through the same
redaction HQ uses elsewhere, so an API key, Bearer value, private key block or `NAME_TOKEN=value` that
a log call includes by mistake shows as `[REDACTED]` in the terminal and service log. The Discord
button token is no longer logged when recording a button press fails.
