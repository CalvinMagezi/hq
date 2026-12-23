package example.hq.spike.ui.chat

import example.hq.spike.data.Topic
import example.hq.spike.data.TopicRef

/** One chip of the strip over the chat. [needs] waits on the owner; [running] is a reply or a helper at work. */
data class StripTopic(val ref: TopicRef, val needs: Boolean, val running: Boolean)

/** The topics list: what is running or waiting, then the other open ones newest first, then the settled ones. */
data class TopicSections(val running: List<Topic>, val recent: List<Topic>, val settled: List<Topic>)

/** Which topics show, and in what order. The server says what is running and what waits; this only sorts it (the web's rules). */
object TopicStripRules {
    const val MAX = 6

    fun needs(t: Topic): Boolean = t.needsOwner || t.chat?.needsOwner == true
    fun running(t: Topic): Boolean = t.running || t.chat?.running == true

    private fun lastAt(t: Topic): String = maxOf(t.chat?.lastReplyAt.orEmpty(), t.lastActivityAt)
    private fun rank(t: Topic): Int = if (needs(t)) 0 else if (running(t)) 1 else 2
    private fun entry(t: Topic) = StripTopic(t.ref, needs(t), running(t))

    /** Waiting on the owner first, then running, then the newest. The open topic is always one of them. */
    fun strip(chats: List<Topic>, open: TopicRef?, max: Int = MAX): List<StripTopic> {
        val sorted = chats.sortedWith(compareBy<Topic> { rank(it) }.thenByDescending { lastAt(it) })
        val shown = sorted.take(max).map(::entry)
        if (open == null || shown.any { it.ref.id == open.id }) return shown
        val mine = sorted.firstOrNull { it.id == open.id }?.let(::entry) ?: StripTopic(open, needs = false, running = false)
        return shown.take(max - 1) + mine
    }

    fun sections(all: List<Topic>, chats: List<Topic>): TopicSections {
        val chatOf = chats.associate { it.id to it.chat }
        val newest = all.map { if (it.chat != null) it else it.copy(chat = chatOf[it.id]) }.sortedByDescending { lastAt(it) }
        val busy = { t: Topic -> needs(t) || running(t) }
        return TopicSections(
            running = newest.filter(busy).sortedBy { rank(it) },
            recent = newest.filter { !busy(it) && it.state != example.hq.spike.data.TopicState.Settled },
            settled = newest.filter { !busy(it) && it.state == example.hq.spike.data.TopicState.Settled },
        )
    }
}
