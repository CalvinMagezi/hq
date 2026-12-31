**A terminal command that is still running is not called done.** When HQ pressed a key while a
command was printing one line over and over, it could read that line as the prompt and report the
command as finished. It now waits for the screen to settle first.
