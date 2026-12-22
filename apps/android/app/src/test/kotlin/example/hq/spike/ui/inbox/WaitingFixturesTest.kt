package example.hq.spike.ui.inbox

import example.hq.spike.data.inboxItem
import java.io.File
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/**
 * One item of each kind that waits for the owner, exactly as HQ sends it. HQ's own tests keep the file true
 * (`crates/hq-web/src/waiting/tests.rs`) and the web app reads the same one, so the three read a request alike.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class WaitingFixturesTest {
    private val fixtures = JSONObject(File("../../../crates/hq-web/tests/fixtures/waiting_items.json").readText())

    private fun card(name: String) = InboxWords.card(inboxItem(fixtures.getJSONObject(name)))

    @Test fun eachKindBecomesItsCardAndItsClosedCardAllowsOnlyWhenHqSaysSo() {
        val expected = mapOf(
            "approval" to (CardKind.Approval to true),
            "approval_send" to (CardKind.Approval to true),
            "approval_loses" to (CardKind.Approval to true),
            "approval_read_first" to (CardKind.Approval to false),
            "ask" to (CardKind.Ask to false),
            "helper_prompt" to (CardKind.HelperAsks to true),
            "sandbox_grant" to (CardKind.SandboxGrant to true),
            "handoff" to (CardKind.Approval to false),
            "desk_cap" to (CardKind.DeskCap to false),
            "paused_helper" to (CardKind.PausedHelper to false),
            "task_review" to (CardKind.TaskReview to false),
            "secret" to (CardKind.Approval to false),
            "sign_in" to (CardKind.SignIn to false),
        )
        assertEquals(expected.keys, fixtures.keys().asSequence().toSet())
        for ((name, want) in expected) {
            val card = card(name)
            assertEquals(name, want.first, card.kind)
            assertEquals(name, want.second, card.canAllow)
        }
    }

    @Test fun aMessageToBeSentIsQuotedAsHqQuotesIt() {
        assertEquals(MessageQuote("a@example.com", listOf("Hello", "See you at 3."), more = true), card("approval_send").sends)
        assertNull(card("approval").sends)
    }

    @Test fun aRequestThatLosesSomethingSaysWhat() {
        val card = card("approval_loses")
        assertEquals(true, card.loses)
        assertEquals("delete", card.verb)
    }
}
