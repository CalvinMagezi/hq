package example.hq.spike.ui.inbox

import example.hq.spike.data.AskFacts
import example.hq.spike.data.HqClient.InboxItem
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Test

class AskInboxWordsTest {
    private val meta = JSONObject(
        """{"ask":{"ask_id":"ask-1","title":"Next for the launcher","context":"Two tasks are free.","risk":"R0",
        "questions":[{"id":"next","header":"Next","question":"What next?","options":[{"id":"a","label":"Go","recommended":true},{"id":"b","label":"Wait"}]}]}}""",
    )

    private fun item(actions: List<String>, ask: AskFacts? = AskFacts.parse(meta)) =
        InboxItem("n1", "action_needed", "Next for the launcher", "Two tasks are free.", "pending", "2026-12-19T10:00:00Z", null, null, null, actions, ask = ask)

    @Test fun anAskItemIsAnAskCardAndNeverAnApproval() {
        val card = InboxWords.card(item(listOf("ask_answer", "snooze", "dismiss")))
        assertEquals(CardKind.Ask, card.kind)
        assertEquals("Next for the launcher", card.title)
        assertEquals("Two tasks are free.", card.body)
        assertFalse(card.canAllow)
        assertNotNull(card.ask)
    }

    @Test fun anAskCardWinsEvenIfAnApproveActionIsListed() {
        assertEquals(CardKind.Ask, InboxWords.card(item(listOf("approve", "reject", "ask_answer"))).kind)
    }

    @Test fun anAskWaitsAheadOfAnApprovalInNeedsYou() {
        val approval = InboxItem("n2", "action_needed", "HQ wants to run bash", "d", "pending", "2026-12-19T09:00:00Z", null, null, null, listOf("approve", "reject"))
        val lists = inboxLists(listOf(approval, item(listOf("ask_answer"))), emptyList())
        assertEquals(listOf(CardKind.Ask, CardKind.Approval), lists.needs.map { it.kind })
    }

    @Test fun anItemWithoutAnAskIsUnchanged() {
        val plain = InboxWords.card(item(listOf("dismiss"), ask = null))
        assertEquals(CardKind.Update, plain.kind)
    }
}
