package example.hq.spike.ui.chat

import example.hq.spike.data.TopicRef
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Test

class ChatKeptTest {
    private fun said(id: String) = UiMessage(id, Speaker.User, id, createdAt = "2026-01-05T10:00:00+00:00")
    private val site = TopicRef("t1", "site", "Site")

    private fun left(vararg m: UiMessage, thread: String = "main", topics: TopicsUi = TopicsUi()) =
        ChatUiState(threadId = thread, messages = m.toList(), hasOlder = true, topics = topics)

    private fun opened(thread: String, chat: TopicRef? = null) = ChatUiState(threadId = thread, topics = TopicsUi(chat = chat))

    @Test fun aChatJustLeftIsDrawnAgainAtOnce() {
        val kept = ChatKept()
        kept.leaving(left(said("a"), said("b")))
        val back = kept.back(opened("main"))
        assertEquals(listOf("a", "b"), back.messages.map { it.id })
        assertEquals(true, back.hasOlder)
        val other = opened("other")
        assertSame(other, kept.back(other))
    }

    @Test fun aTopicsChatComesBackWithWhatWasSaidElsewhere() {
        val kept = ChatKept()
        val past = TopicPast("t1", listOf(TopicThread.elsewhere(said("m1"))), older = false)
        kept.leaving(left(thread = "th", topics = TopicsUi(chat = site, chatPast = past)))
        assertEquals(past, kept.back(opened("th", chat = site)).topics.chatPast)
        // Under another topic's name (a merge), it is not drawn.
        assertNull(kept.back(opened("th", chat = TopicRef("t2", "other", "Other"))).topics.chatPast)
    }

    @Test fun whatIsStillOnItsWayIsLeftToTheOutbox() {
        val kept = ChatKept()
        kept.leaving(left(said("a"), said("local-1").copy(sending = true), said("streamed-2"), said("q").copy(queued = true)))
        assertEquals(listOf("a"), kept.back(opened("main")).messages.map { it.id })
    }

    @Test fun anOldPlaceAndAPrivateChatAreNotHeld() {
        val kept = ChatKept()
        kept.leaving(left(said("a")))
        kept.leaving(left(said("old")).copy(hasNewer = true))
        assertEquals(emptyList<UiMessage>(), kept.back(opened("main")).messages)
        kept.leaving(left(said("secret"), thread = "p").copy(chats = listOf(ChatRow("p", "p", "", isPrivate = true))))
        assertEquals(emptyList<UiMessage>(), kept.back(opened("p")).messages)
    }

    @Test fun onlyTheLastFewAreHeld() {
        val kept = ChatKept(room = 2)
        listOf("a", "b", "c").forEach { kept.leaving(left(said(it), thread = it)) }
        assertEquals(emptyList<UiMessage>(), kept.back(opened("a")).messages)
        assertEquals(listOf("c"), kept.back(opened("c")).messages.map { it.id })
    }
}
