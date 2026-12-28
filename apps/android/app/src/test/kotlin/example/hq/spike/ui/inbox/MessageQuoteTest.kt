package example.hq.spike.ui.inbox

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import example.hq.spike.ui.theme.HqTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** A request to send something quotes the message, and one request has one live answer on the screen. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w390dp-h1200dp-xxhdpi")
class MessageQuoteTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @org.junit.Before fun english() = java.util.Locale.setDefault(java.util.Locale.ENGLISH)

    @Test fun aLongerMessageShowsAnEllipsisAndAShortOneNone() {
        assertEquals("Hi\nThank you.…", MessageQuote(null, listOf("Hi", "Thank you."), more = true).shown)
        assertEquals("On my way", MessageQuote("team", listOf("On my way"), more = false).shown)
    }

    // ---------------------------------------------------------------- the card

    private fun card(id: String = "a1", title: String = "Send a message to the supplier", sends: MessageQuote? = null) =
        InboxCard(id, CardKind.Approval, title, "HQ wants to run send_message", "", "2025-01-01T00:00:00Z", CardIcon.Info, null, true, "Allow", null, "", "pending", threadId = "th-1", sends = sends)

    private val quote = MessageQuote("supplier@example.com", listOf("Hi, can you confirm the delivery cost?", "Thank you."), more = false)

    private fun showNeeds(cards: List<InboxCard>, actions: InboxActions = InboxActions()) {
        rule.setContent { HqTheme { ChatNeeds(cards, InboxUi(loaded = true, needs = cards), actions) } }
    }

    @Test fun theCardQuotesTheMessageNotTheToolCall() {
        showNeeds(listOf(card(sends = quote)))
        rule.onNodeWithText("To supplier@example.com").assertIsDisplayed()
        rule.onNodeWithText("“Hi, can you confirm the delivery cost?\nThank you.”").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithText("HQ wants to run send_message").fetchSemanticsNodes().size)
    }

    @Test fun aCardWithNoMessageKeepsItsOwnWords() {
        showNeeds(listOf(card()))
        rule.onNodeWithText("HQ wants to run send_message").assertIsDisplayed()
    }

    @Test fun inTheThreadTheRequestHasOneLiveAllowOnce() {
        var allowed = 0
        showNeeds(listOf(card(sends = quote)), InboxActions(onAllow = { allowed++ }))
        assertEquals(1, rule.onAllNodesWithText("Allow once").fetchSemanticsNodes().size)
        rule.onNodeWithText("Allow once").performClick()
        assertEquals(1, allowed)
    }
}
