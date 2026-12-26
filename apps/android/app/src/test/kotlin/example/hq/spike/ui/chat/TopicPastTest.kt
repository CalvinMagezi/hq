package example.hq.spike.ui.chat

import example.hq.spike.data.LinkedTask
import example.hq.spike.data.Topic
import example.hq.spike.data.TopicDetail
import example.hq.spike.data.TopicRef
import example.hq.spike.data.TopicStarters
import example.hq.spike.data.TopicState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Test

class TopicPastTest {
    private fun at(minute: Int) = "2026-01-05T10:%02d:00+00:00".format(minute)
    private fun mine(id: String, minute: Int?) = UiMessage(id, Speaker.User, id, createdAt = minute?.let(::at).orEmpty())
    private fun said(id: String, minute: Int) = TopicThread.elsewhere(mine(id, minute))
    private fun past(vararg m: UiMessage) = TopicPast("t1", m.toList(), older = false)
    private fun ids(m: List<UiMessage>) = m.map { it.id }

    @Test fun whatWasSaidElsewhereStandsAmongTheChatsOwnMessagesInTimeOrder() {
        val chat = listOf(mine("c1", 3), mine("c2", 7), mine("fresh", null))
        val all = TopicThread.merge(chat, past(said("m1", 1), said("c1", 3), said("m2", 5), said("m3", 9)), hasOlder = false, hasNewer = false)
        assertEquals(listOf("m1", "c1", "m2", "c2", "m3", "fresh"), ids(all))
        // The chat's own copy stands for a message held twice, so it can still be edited.
        assertFalse(all[1].elsewhere)
    }

    @Test fun nothingIsAddedBeyondTheWindowOfTheChat() {
        val chat = listOf(mine("c1", 3), mine("c2", 7))
        val from = past(said("m1", 1), said("m2", 5), said("m3", 9))
        assertEquals(listOf("c1", "m2", "c2", "m3"), ids(TopicThread.merge(chat, from, hasOlder = true, hasNewer = false)))
        assertEquals(listOf("m1", "c1", "m2", "c2"), ids(TopicThread.merge(chat, from, hasOlder = false, hasNewer = true)))
        assertEquals(listOf("m1", "m2", "m3"), ids(TopicThread.merge(emptyList(), from, hasOlder = false, hasNewer = false)))
    }

    @Test fun aMessageSentFromThisPhoneIsNotShownTwice() {
        val sent = mine("local-1", 3).copy(clientId = "local-1", sending = true)
        val saved = said("server-1", 3).copy(clientId = "local-1")
        assertEquals(listOf("local-1"), ids(TopicThread.merge(listOf(sent), past(saved), hasOlder = false, hasNewer = false)))
    }

    @Test fun editRegenerateAndButtonsStayWithTheChatAMessageWasSaidIn() {
        val asked = said("m1", 1)
        assertFalse(MessageSheetRules.canEdit(asked, running = false, inTopic = false))
        val reply = TopicThread.elsewhere(UiMessage("r1", Speaker.Reply, "Pick one", quickReplies = listOf("Yes")))
        assertFalse(MessageSheetRules.canRegenerate(reply, reply, running = false, inTopic = false))
        assertEquals(emptyList<String>(), reply.quickReplies)
    }

    @Test fun whatIsOpenAndTheReadyMessagesSitBesideTheBoxOnlyWhileNoReplyIsBeingWritten() {
        val tasks = listOf(LinkedTask("1", "SITE-1", "Task", "blocked", false, null))
        val topic = Topic(TopicRef("t1", "site", "Site"), TopicState.Open, false, null, at(0), at(1), null, 1, folded = false, needsOwner = false, running = false)
        val detail = TopicDetail(topic, 1, tasks, emptyList(), emptyList(), emptyList(), null, starters = TopicStarters(listOf("Where does this stand?"), null))
        val idle = ChatUiState(topics = TopicsUi(chat = TopicRef("t1", "site", "Site"), chatDetail = detail, chatPast = past(said("m1", 1))))
        assertEquals(tasks, TopicStart.open(idle))
        assertEquals(listOf("Where does this stand?"), TopicStart.under(idle))
        assertEquals(emptyList<LinkedTask>(), TopicStart.open(idle.copy(failed = true)))
        // Without the conversation on screen they stay at the top, where the intro draws them.
        assertEquals(emptyList<LinkedTask>(), TopicStart.open(idle.copy(topics = idle.topics.copy(chatPast = null))))
    }
}
