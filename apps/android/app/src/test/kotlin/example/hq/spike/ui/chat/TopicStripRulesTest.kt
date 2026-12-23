package example.hq.spike.ui.chat

import example.hq.spike.data.Topic
import example.hq.spike.data.TopicRef
import example.hq.spike.data.TopicsWire
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class TopicStripRulesTest {
    private fun topic(id: String, chat: String? = null, state: String = "open"): Topic {
        val extra = if (chat == null) "" else ""","chat":{"thread_id":"th-$id",$chat}"""
        return TopicsWire.topics("""{"topics":[{"id":"$id","tag":"$id","name":"$id","state":"$state","last_activity_at":"2026-01-01T10:00:00Z"$extra}]}""").single()
    }

    private val quiet = topic("quiet", """"running":false""")
    private val newer = topic("newer", """"last_reply_at":"2026-01-02T10:00:00Z"""")
    private val working = topic("working", """"running":true""")
    private val waiting = topic("waiting", """"needs_owner":true""")

    @Test
    fun aRowCarriesItsChatAndAPageCarriesItBeside() {
        assertEquals("th-working", working.chat?.threadId)
        assertNull(topic("none").chat)
        val page = TopicsWire.detail("""{"topic":{"id":"a","tag":"a","name":"A"},"chat":{"thread_id":"th-a","running":true}}""")
        assertEquals("th-a", page?.topic?.chat?.threadId)
    }

    @Test
    fun whatWaitsComesFirstThenWhatRunsThenTheNewest() {
        val strip = TopicStripRules.strip(listOf(quiet, newer, working, waiting), open = null)
        assertEquals(listOf("waiting", "working", "newer", "quiet"), strip.map { it.ref.id })
        assertEquals(listOf(true, false, false, false), strip.map { it.needs })
        assertEquals(listOf(false, true, false, false), strip.map { it.running })
    }

    @Test
    fun theOpenTopicIsAlwaysThereEvenPastTheLimitOrBeforeItIsListed() {
        val strip = TopicStripRules.strip(listOf(waiting, working, quiet), open = quiet.ref, max = 2)
        assertEquals(listOf("waiting", "quiet"), strip.map { it.ref.id })
        val fresh = TopicStripRules.strip(emptyList(), open = TopicRef("new", "new", "New"))
        assertEquals(listOf("new"), fresh.map { it.ref.id })
    }

    @Test
    fun theListGroupsRunningRecentAndSettledAndTakesChatStateFromTheChats() {
        val all = listOf(topic("a"), topic("b"), topic("done", state = "settled"))
        val out = TopicStripRules.sections(all, listOf(topic("b", """"needs_owner":true""")))
        assertEquals(listOf("b"), out.running.map { it.id })
        assertEquals(listOf("a"), out.recent.map { it.id })
        assertEquals(listOf("done"), out.settled.map { it.id })
    }
}
