package example.hq.spike.data

/** The merge request from an edge diff card is held in the chat outbox, so a socket that drops after the thread was opened cannot lose it. False when the outbox is full. */
fun ChatOutbox.queueEdgeMerge(threadId: String, prompt: String, nowMs: Long): Boolean =
    add(ChatOutbox.Entry("edge-merge-$nowMs", threadId, prompt, prompt, emptyList(), nowMs)) == ChatOutbox.Added.Ok
