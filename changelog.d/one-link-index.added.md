**Everything about one thing, in one answer.** `vault_backlinks` now takes a note, a task id or a
topic `#tag` and answers with what is connected to it: the notes, the tasks and the topics. It reads
the note index, so it no longer opens every note on each call, and a note renamed outside HQ keeps its
task links, topics and history. Outside agents can now read a topic's summary with `topic_read`
(not its messages).
