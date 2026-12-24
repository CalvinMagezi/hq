package example.hq.spike.ui.chat

import example.hq.spike.data.Topic
import example.hq.spike.data.TopicsWire
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.time.Instant

class TopicListRulesTest {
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
    fun whatWaitsIsApartFromWhatHqIsWorkingOnAndTheRestIsNewestFirst() {
        val out = TopicListRules.sections(listOf(quiet, newer, working, waiting), emptyList())
        assertEquals(listOf("waiting"), out.needs.map { it.id })
        assertEquals(listOf("working"), out.working.map { it.id })
        assertEquals(listOf("newer", "quiet"), out.recent.map { it.id })
    }

    @Test
    fun aNewAnswerIsItsOwnGroupAndANumberOnTheTabUntilItWaitsOrRuns() {
        val answered = topic("answered", """"unread":true""")
        val settled = topic("settled", """"unread":true""", state = "settled")
        val asks = topic("asks", """"unread":true,"needs_owner":true""")
        val out = TopicListRules.sections(listOf(quiet, answered, settled, asks), emptyList())
        assertEquals(listOf("answered", "settled"), out.unread.map { it.id })
        assertEquals(listOf("asks"), out.needs.map { it.id })
        assertEquals(listOf("quiet"), out.recent.map { it.id })
        assertTrue(out.settled.isEmpty())
        assertEquals(3, TopicListRules.unreadCount(TopicsUi(chats = listOf(quiet, answered, settled, asks))))
    }

    @Test
    fun theListSaysWhetherItCarriesTheChats() {
        assertTrue(TopicsWire.topicSet("""{"topics":[{"id":"a","tag":"a","name":"A"}],"chats":true}""").withChats)
        assertFalse("an older HQ", TopicsWire.topicSet("""{"topics":[]}""").withChats)
    }

    @Test
    fun theListTakesChatStateFromTheChatsAndKeepsSettledOnesApart() {
        val all = listOf(topic("a"), topic("b"), topic("done", state = "settled"))
        val out = TopicListRules.sections(all, listOf(topic("b", """"needs_owner":true""")))
        assertEquals(listOf("b"), out.needs.map { it.id })
        assertEquals(listOf("a"), out.recent.map { it.id })
        assertEquals(listOf("done"), out.settled.map { it.id })
    }

    @Test
    fun aSearchLooksAtTheNameTheTagAndWhereItStands() {
        val all = listOf(topic("farm"), topic("house").copy(line = "Waiting for the Farm quote"), topic("other"))
        assertEquals(listOf("farm", "house"), TopicListRules.matching(all, " #FARM ").map { it.id })
        assertEquals(all, TopicListRules.matching(all, "  "))
        assertTrue(TopicListRules.sections(TopicListRules.matching(all, "zebra"), emptyList()).none)
    }

    @Test
    fun aTopicIsNewForADay() {
        val now = Instant.parse("2026-01-02T12:00:00Z")
        assertTrue(TopicListRules.isNew(quiet.copy(createdAt = "2026-01-02T06:00:00+03:00"), now))
        assertFalse(TopicListRules.isNew(quiet.copy(createdAt = "2026-01-01T11:00:00Z"), now))
        assertFalse(TopicListRules.isNew(quiet.copy(createdAt = ""), now))
    }

    @Test
    fun theTabHasADotWhileAReplyOrAHelperRunsInAnyTopic() {
        assertFalse(TopicListRules.anyRunning(TopicsUi(chats = listOf(quiet), list = TopicList(listOf(waiting)))))
        assertTrue(TopicListRules.anyRunning(TopicsUi(chats = listOf(working))))
        assertTrue(TopicListRules.anyRunning(TopicsUi(list = TopicList(listOf(topic("x").copy(running = true))))))
    }
}
