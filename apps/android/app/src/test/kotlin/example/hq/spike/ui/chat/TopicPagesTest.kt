package example.hq.spike.ui.chat

import example.hq.spike.data.TopicRef
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class TopicPagesTest {
    private val rent = TopicRef("t1", "rent", "Rent")
    private fun m(id: String, queued: Boolean = false, topic: String? = null, sending: Boolean = false) =
        UiMessage(id, Speaker.User, id, queued = queued, topic = topic, sending = sending)

    @Test fun whatTheChatAppendedAfterTheAnchorIsDrawnAtTheFootOfThePage() {
        val page = TopicPage(rent, messages = listOf(m("p1")), afterId = "main2")
        val chat = listOf(m("main1"), m("main2"), m("local-9", sending = true), m("streamed-1"))
        assertEquals(listOf("local-9", "streamed-1"), TopicPages.tail(chat, page).map { it.id })
    }

    @Test fun aMessageThePageAlreadyHoldsIsNotDrawnTwice() {
        val page = TopicPage(rent, messages = listOf(m("p1"), m("local-9")), afterId = "main1")
        assertEquals(emptyList<String>(), TopicPages.tail(listOf(m("main1"), m("local-9")), page).map { it.id })
    }

    @Test fun withTheAnchorGoneOnlyThisTopicsWaitingMessagesFollow() {
        val page = TopicPage(rent, afterId = "gone")
        val chat = listOf(m("x"), m("q1", queued = true, topic = "t1"), m("q2", queued = true), m("q3", queued = true, topic = "other"))
        assertEquals(listOf("q1"), TopicPages.tail(chat, page).map { it.id })
    }

    @Test fun aWaitingMessageOfTheMainChatIsNeverOnATopicPage() {
        val page = TopicPage(rent, afterId = "main1")
        assertEquals(emptyList<String>(), TopicPages.tail(listOf(m("main1"), m("q", queued = true)), page).map { it.id })
    }

    @Test fun theAnchorIsTheLastSavedMessage() {
        assertEquals("b", TopicPages.anchor(listOf(m("a"), m("b"), m("local-1", sending = true), m("streamed-2"), m("q", queued = true))))
        assertNull(TopicPages.anchor(listOf(m("local-1"))))
    }

    @Test fun aMessageIsFoundInTheChatOrOnTheOpenPage() {
        val s = ChatUiState(messages = listOf(m("a")), topics = TopicsUi(page = TopicPage(rent, messages = listOf(m("p1")))))
        assertEquals("p1", s.findMessage("p1")?.id)
        assertEquals("a", s.findMessage("a")?.id)
        assertNull(s.findMessage("zzz"))
        val starred = s.mapMessages { it.copy(starred = true) }
        assertEquals(true, starred.topics.page?.messages?.single()?.starred)
        assertEquals(true, starred.messages.single().starred)
    }

    @Test fun whereItStandsLeavesOutTheMessageCodesAndKeepsTheRest() {
        assertEquals("## Open\n- Rent is due (Friday)\n- Paid twice.", TopicPages.stands("## Open\n- Rent is due (Friday) (m:1a2b3c4d)\n- Paid twice [m:1a2b3c4d, m:5e6f7a8b]."))
        assertNull(TopicPages.stands("(m:1a2b3c4d)"))
        assertNull(TopicPages.stands(null))
    }
}
