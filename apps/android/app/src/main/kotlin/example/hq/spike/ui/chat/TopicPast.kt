package example.hq.spike.ui.chat

import example.hq.spike.data.Instants

/** What was said about the open topic chat's topic, as the server's topic page has it: the newest stretch of it, the chat's own messages included. */
data class TopicPast(
    val topicId: String,
    /** Oldest first, each marked [UiMessage.elsewhere]; the chat's own copy of a message takes its place when both are held. */
    val messages: List<UiMessage>,
    /** More was said before these: it is read on the topic's page. */
    val older: Boolean,
)

/**
 * A topic's chat drawn as the whole conversation: what was said about the topic in the main chat stands among the chat's own messages, in time order,
 * so opening a topic lands on the last thing said instead of on an empty page.
 */
object TopicThread {
    /**
     * [chat] with what [past] holds beyond it. With [hasOlder], nothing older than the chat's window is added (it would read as if it followed on);
     * with [hasNewer], nothing newer than it.
     */
    fun merge(chat: List<UiMessage>, past: TopicPast?, hasOlder: Boolean, hasNewer: Boolean): List<UiMessage> {
        if (past == null || past.messages.isEmpty()) return chat
        val ids = chat.mapTo(HashSet()) { it.id }
        val clientIds = chat.mapNotNullTo(HashSet()) { it.clientId }
        val times = chat.map { Instants.parse(it.createdAt) }
        val from = if (hasOlder) times.firstOrNull { it != null } ?: return chat else null
        val until = if (hasNewer) times.lastOrNull { it != null } ?: return chat else null
        val others = past.messages.filter { m ->
            if (m.id in ids || (m.clientId != null && m.clientId in clientIds)) return@filter false
            val at = Instants.parse(m.createdAt) ?: return@filter false
            (from == null || !at.isBefore(from)) && (until == null || !at.isAfter(until))
        }
        if (others.isEmpty()) return chat
        val out = ArrayList<UiMessage>(chat.size + others.size)
        var next = 0
        chat.forEachIndexed { i, mine ->
            // A message with no time yet (a reply that just finished, one still waiting) is newer than anything read from the server.
            val at = times[i]
            while (next < others.size && (at == null || Instants.parse(others[next].createdAt)!!.isBefore(at))) out += others[next++]
            out += mine
        }
        while (next < others.size) out += others[next++]
        return out
    }

    /** True when the conversation is on screen under the intro, so the intro does not repeat it. */
    fun shows(past: TopicPast?): Boolean = past?.messages?.isNotEmpty() == true

    /** A message read from the topic page. What it offers to answer belongs to the chat it was said in, so no buttons are drawn from it here. */
    fun elsewhere(m: UiMessage): UiMessage = m.copy(elsewhere = true, offer = null, quickReplies = emptyList())
}
