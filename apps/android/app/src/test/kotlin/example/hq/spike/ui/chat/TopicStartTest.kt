package example.hq.spike.ui.chat

import example.hq.spike.data.Topic
import example.hq.spike.data.TopicCard
import example.hq.spike.data.TopicChat
import example.hq.spike.data.TopicRef
import example.hq.spike.data.TopicState
import example.hq.spike.data.TopicsWire
import example.hq.spike.data.WorkMeta
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** What an opened topic offers, and the cards under a reply that lead to one. */
class TopicStartTest {
    private val ref = TopicRef("t1", "website", "Website")

    private fun detail(starters: String, recent: String = "[]") =
        TopicsWire.detail("""{"topic":{"id":"t1","tag":"website","name":"Website"},"starters":$starters,"recent":$recent}""")!!

    private fun state(after: String, last: UiMessage) = ChatUiState(
        messages = listOf(last),
        topics = TopicsUi(chat = ref, chatDetail = detail("""{"items":["Draft the menu"," "],"after":"$after"}""")),
    )

    @Test fun `the page of a topic carries what was last said and the ready messages`() {
        val d = detail("""{"items":["Draft the menu"]}""", """[{"message_id":"m1","role":"user","text":"the menu","created_at":"2026-01-01T10:00:00Z"},{"role":"user","text":"no id"},{"message_id":"m2","role":"assistant","text":""}]""")
        assertEquals(listOf("m1"), d.recent.map { it.messageId })
        assertTrue(d.recent.single().byOwner)
        assertNull(d.starters!!.after)
        val old = TopicsWire.detail("""{"topic":{"id":"t1","tag":"website","name":"Website"}}""")!!
        assertTrue(old.recent.isEmpty())
        assertNull(old.starters)
    }

    @Test fun `ready messages stand under the message they were made for and nowhere else`() {
        val said = UiMessage("m9", Speaker.Reply, "Done.")
        assertEquals(listOf("Draft the menu"), TopicStart.under(state("m9", said)))
        assertTrue(TopicStart.under(state("m8", said)).isEmpty())
        assertTrue(TopicStart.under(state("m9", said).copy(hasNewer = true)).isEmpty())
        val asks = said.copy(quickReplies = listOf("Yes", "No"), createdAt = java.time.Instant.now().toString())
        assertTrue(TopicStart.under(state("m9", asks)).isEmpty())
        assertTrue(TopicStart.under(state("m9", said).let { it.copy(topics = it.topics.copy(chat = null)) }).isEmpty())
    }

    @Test fun `cards keep their place in HQ's list when one of them is not known`() {
        val meta = WorkMeta.from(JSONObject("""{"topic_cards":[{"kind":"later","name":"X"},{"kind":"offer","name":"Laptop","prompt":"Compare three"},
            {"kind":"sent","name":"Website","prompt":"Fix it","topic":{"id":"t1","tag":"website","name":"Website"}},{"kind":"offer","name":"Y","answer":"declined"}],
            "topic_rollup":{"topic_id":"t1","tag":"website","name":"Website"}}"""))
        assertEquals(listOf(null, "Laptop", "Website", "Y"), meta.topicCards.map { it?.name })
        assertTrue(meta.topicCards[1]!!.offer && meta.topicCards[1]!!.topic == null)
        assertEquals(TopicCard.Answer.Declined, meta.topicCards[3]!!.answer)
        assertEquals(ref, meta.reportsOn)
        assertNull(WorkMeta.from(JSONObject("""{"topic_rollup":{"tag":"x"}}""")).reportsOn)
    }

    @Test fun `a card says what waits before what runs`() {
        fun topic(running: Boolean, needs: Boolean, unread: Boolean) =
            Topic(ref, TopicState.Open, false, null, "", "", null, 1, false, false, false, TopicChat("th", running, needs, null, unread))
        assertEquals(TopicNow.NeedsYou, TopicNow.of(topic(running = true, needs = true, unread = true)))
        assertEquals(TopicNow.Working, TopicNow.of(topic(running = true, needs = false, unread = false)))
        assertEquals(TopicNow.Answered, TopicNow.of(topic(running = false, needs = false, unread = true)))
        assertNull(TopicNow.of(topic(running = false, needs = false, unread = false)))
        assertNull(TopicNow.of(null))
    }
}
