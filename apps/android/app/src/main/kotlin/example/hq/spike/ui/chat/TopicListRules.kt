package example.hq.spike.ui.chat

import example.hq.spike.data.Topic
import example.hq.spike.data.TopicState
import java.time.Duration
import java.time.Instant
import java.time.OffsetDateTime
import java.time.format.DateTimeParseException

/** The Topics screen: what waits on the owner, new answers, what HQ is working on, the other open ones newest first, then the settled ones. */
data class TopicSections(val needs: List<Topic>, val unread: List<Topic>, val working: List<Topic>, val recent: List<Topic>, val settled: List<Topic>) {
    val none: Boolean get() = needs.isEmpty() && unread.isEmpty() && working.isEmpty() && recent.isEmpty() && settled.isEmpty()
}

/** Which topics show, and in what order. The server says what is running and what waits; this only sorts it (the web's rules). */
object TopicListRules {
    private val NEW_FOR: Duration = Duration.ofDays(1)

    fun needs(t: Topic): Boolean = t.needsOwner || t.chat?.needsOwner == true
    fun running(t: Topic): Boolean = t.running || t.chat?.running == true

    /** HQ answered in the topic's own chat since the owner last looked at it. */
    fun unread(t: Topic): Boolean = t.chat?.unread == true

    /** How many topics have such an answer: the number on the Topics tab. */
    fun unreadCount(topics: TopicsUi): Int = topics.chats.count(::unread)

    /** A reply or a helper is at work in some topic: the dot on the Topics tab. */
    fun anyRunning(topics: TopicsUi): Boolean = topics.chats.any(::running) || topics.list.topics.orEmpty().any(::running)

    private fun lastAt(t: Topic): String = maxOf(t.chat?.lastReplyAt.orEmpty(), t.lastActivityAt)

    /** The topics whose name, tag or line of where it stands holds [query]. */
    fun matching(all: List<Topic>, query: String): List<Topic> {
        val asked = query.trim().removePrefix("#")
        return if (asked.isEmpty()) all else all.filter { t -> listOfNotNull(t.name, t.tag, t.line).any { it.contains(asked, ignoreCase = true) } }
    }

    fun sections(all: List<Topic>, chats: List<Topic>): TopicSections {
        val chatOf = chats.associate { it.id to it.chat }
        val newest = all.map { if (it.chat != null) it else it.copy(chat = chatOf[it.id]) }.sortedByDescending { lastAt(it) }
        val (waiting, others) = newest.partition(::needs)
        val (working, quiet) = others.partition(::running)
        val (answered, rest) = quiet.partition(::unread)
        val (settled, recent) = rest.partition { it.state == TopicState.Settled }
        return TopicSections(waiting, answered, working, recent, settled)
    }

    /** Made within the last day, so a topic HQ has just sorted out stands apart from the ones already known. */
    fun isNew(t: Topic, now: Instant): Boolean {
        val made = try { OffsetDateTime.parse(t.createdAt).toInstant() } catch (e: DateTimeParseException) { return false }
        return Duration.between(made, now) < NEW_FOR
    }
}
