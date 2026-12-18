**Config backups from a chat edit are owner-only.** A backup made when HQ changes a setting from chat
now gets the file mode 0600 whatever the old config's mode was, so a config left world-readable no
longer leaves world-readable copies of its keys, and a config put back after a failed reload is 0600 too.
