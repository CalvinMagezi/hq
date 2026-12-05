package example.hq.spike.ui.chat

import example.hq.spike.data.FoldOffer
import example.hq.spike.data.TopicsConfig
import example.hq.spike.data.WorkMeta
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class TopicPicksTest {
    private fun m(id: String, off: Boolean = false, queued: Boolean = false, sending: Boolean = false, offer: FoldOffer? = null) =
        UiMessage(id, Speaker.User, id, offRecord = off, queued = queued, sending = sending, work = WorkMeta(foldOffer = offer))

    @Test fun onlyASavedMessageThatIsNotOffTheRecordCanBePicked() {
        assertTrue(TopicPicks.pickable(m("a")))
        assertFalse(TopicPicks.pickable(m("local-1")))
        assertFalse(TopicPicks.pickable(m("streamed-1")))
        assertFalse(TopicPicks.pickable(m("b", off = true)))
        assertFalse(TopicPicks.pickable(m("c", queued = true)))
        assertFalse(TopicPicks.pickable(m("d", sending = true)))
    }

    @Test fun aTapAddsOrRemovesAndTheServerGetsTheOrderTheyAreShownIn() {
        var ids = emptySet<String>()
        ids = TopicPicks.toggled(ids, "c")
        ids = TopicPicks.toggled(ids, "a")
        ids = TopicPicks.toggled(ids, "b")
        ids = TopicPicks.toggled(ids, "b")
        assertEquals(setOf("c", "a"), ids)
        assertEquals(listOf("a", "c"), TopicPicks.inOrder(listOf(m("a"), m("b"), m("c")), ids))
    }

    @Test fun theSameSubjectInAnyCaseOrSpacingIsOneSubject() {
        assertEquals("supplier quote", FoldDeclines.key("  Supplier   QUOTE "))
        assertEquals(listOf("a", "b"), FoldDeclines.with(listOf("b", "a"), " B "))
        assertEquals(listOf("a"), FoldDeclines.with(listOf("a"), "   "))
    }

    @Test fun onlyTheNewestTwoHundredRefusalsAreKept() {
        var list = emptyList<String>()
        repeat(FoldDeclines.KEEP + 20) { list = FoldDeclines.with(list, "subject $it") }
        assertEquals(FoldDeclines.KEEP, list.size)
        assertEquals("subject 219", list.last())
        assertFalse("subject 0" in list)
    }

    private val on = TopicsUi(config = TopicsConfig(1, true, 60, 7))
    private val offer = FoldOffer("Supplier quote", listOf("a", "b"))

    @Test fun theOfferIsDrawnOnlyForTheNewestMessageWhileNothingIsBeingWritten() {
        val s = ChatUiState(messages = listOf(m("a"), m("b", offer = offer)), topics = on)
        assertEquals(offer, TopicsSuggestion.offer(s))
        assertNull(TopicsSuggestion.offer(s.copy(messages = listOf(m("b", offer = offer), m("c")))))
        assertNull(TopicsSuggestion.offer(s.copy(live = LiveReply())))
        assertNull(TopicsSuggestion.offer(s.copy(topics = TopicsUi())))
    }

    @Test fun anOfferThatWasFoldedOrRefusedIsNotDrawnAgain() {
        val s = ChatUiState(messages = listOf(m("b", offer = offer)), topics = on.copy(offerGone = setOf(FoldDeclines.key("supplier  QUOTE"))))
        assertNull(TopicsSuggestion.offer(s))
    }
}
