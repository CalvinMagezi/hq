**A coding session can remind itself later.** `agent_message_send` takes an optional `delay_secs` (30 to 86400).
With it a session can message itself, for example "check CI in five minutes", and then finish its turn
or do other work. When the time comes and the session is idle, HQ types the note in, framed as the session's
own note rather than a message from you or a peer. It arrives within about a minute of its time. A session
may have ten waiting at once.
