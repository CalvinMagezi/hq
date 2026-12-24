package example.hq.spike.ui.inbox

import example.hq.spike.data.inboxItem
import java.io.File
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** What the tray brings along, read from the items exactly as HQ sends them. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class NeedsTrayTest {
    private val fixtures = JSONObject(File("../../../crates/hq-web/tests/fixtures/waiting_items.json").readText())

    private fun card(name: String, at: String = "2026-01-02T00:00:00Z") = InboxWords.card(inboxItem(fixtures.getJSONObject(name))).copy(createdAt = at)

    @Test fun whatHoldsWorkUpIsHeldOldestFirstAndFinishedWorkIsNot() {
        val ui = InboxUi(needs = listOf(card("approval", "2026-01-03T00:00:00Z"), card("task_review", "2026-01-01T00:00:00Z"), card("desk_cap"), card("handoff")))
        assertEquals(listOf(CardKind.DeskCap, CardKind.Approval), NeedsTray.held(ui).map { it.kind })
    }

    @Test fun aCardKnowsTheTopicItWasRaisedIn() {
        val raw = JSONObject(fixtures.getJSONObject("approval").toString()).put("chat_topic", JSONObject("{\"id\":\"tp\",\"tag\":\"shop\",\"name\":\"Shop website\"}"))
        assertEquals("Shop website", InboxWords.card(inboxItem(raw)).topic?.name)
        assertEquals("the main chat's cards name none", null, card("approval").topic)
    }

    @Test fun aSilencedOrClearedCardStaysOutOfTheTray() {
        val silenced = card("approval").copy(silenced = true)
        val cleared = card("desk_cap")
        assertEquals(emptyList<InboxCard>(), NeedsTray.held(InboxUi(needs = listOf(silenced, cleared), cleared = setOf(cleared.id))))
    }

    @Test fun theStripAnswersOnlyWhatACardMayAnswerClosed() {
        assertEquals(NeedsTray.Buttons.AllowOrNot, NeedsTray.buttons(card("approval")))
        assertEquals(NeedsTray.Buttons.AllowOrNot, NeedsTray.buttons(card("helper_prompt")))
        assertEquals(NeedsTray.Buttons.StopOrGo, NeedsTray.buttons(card("paused_helper")))
        for (name in listOf("approval_read_first", "ask", "sandbox_grant", "sign_in")) assertEquals(name, NeedsTray.Buttons.Review, NeedsTray.buttons(card(name)))
    }

    @Test fun thePageKeepsItsPlaceWhenTheListMoves() {
        assertEquals(1, NeedsTray.at(listOf("a", "b", "c"), "b", 0))
        assertEquals(1, NeedsTray.at(listOf("a", "c"), "b", 1))
        assertEquals(0, NeedsTray.at(listOf("a"), "c", 2))
    }
}
