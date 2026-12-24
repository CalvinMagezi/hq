package example.hq.spike.ui.chat

import example.hq.spike.data.HqClient
import example.hq.spike.data.TopicRef
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class TopicsControllerTest {
    private val ref = TopicRef("t1", "farm", "Farm")

    private fun closedWith(pick: TopicPick): TopicsUi {
        val state = MutableStateFlow(ChatUiState(topics = TopicsUi(page = TopicPage(ref), pick = pick)))
        val client = HqClient({ "t" }, "http://127.0.0.1:1")
        TopicsController(client, state, CoroutineScope(Dispatchers.Unconfined), { null }, { error("no messages here") }, { it }).closeTopic()
        return state.value.topics
    }

    @Test fun closingATopicEndsPickingMessagesOutOfIt() {
        val after = closedWith(TopicPick(PickMode.Move, from = ref))
        assertNull(after.page)
        assertNull("the bar for moving would stay over the chat, in place of the message box", after.pick)
    }

    @Test fun closingATopicLeavesAFoldInTheChatAlone() {
        assertEquals(setOf("m1"), closedWith(TopicPick(PickMode.Fold, setOf("m1"))).pick?.ids)
    }
}
