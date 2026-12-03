package example.hq.spike.ui.inbox

import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import example.hq.spike.ui.shell.LocalNeedsLayerOpen
import example.hq.spike.ui.theme.HqTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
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

    private val send = """{"to":"supplier@example.com","subject":"Delivery","body":"Hi, can you confirm the delivery cost per trip before Friday?\n\nThank you.\nBest wishes\nA. Person"}"""

    // ---------------------------------------------------------------- the words

    @Test fun aSendQuotesTheFirstTwoLinesAndWhoItGoesTo() {
        val q = MessageQuotes.of("send_message", send)!!
        assertEquals("supplier@example.com", q.to)
        assertEquals(listOf("Hi, can you confirm the delivery cost per trip before Friday?", "Thank you."), q.lines)
        assertEquals(true, q.more)
        assertEquals("Hi, can you confirm the delivery cost per trip before Friday?\nThank you.…", q.shown)
    }

    @Test fun aShortMessageIsQuotedWholeWithNoEllipsis() {
        val q = MessageQuotes.of("telegram_send", """{"chat":"team","text":"On my way"}""")!!
        assertEquals("team", q.to)
        assertEquals("On my way", q.shown)
        assertFalse(q.more)
    }

    @Test fun theArgumentsMayBeWrappedAndTheRecipientsAList() {
        val q = MessageQuotes.of("gmail_send", """{"args":{"to":["a@example.com","b@example.com"],"body":"See you at nine."}}""")!!
        assertEquals("a@example.com, b@example.com", q.to)
        assertEquals("See you at nine.", q.shown)
        val nested = MessageQuotes.of("send", """{"message":{"to":"c@example.com","text":"Done."}}""")!!
        assertEquals("c@example.com", nested.to)
        assertEquals("Done.", nested.shown)
    }

    @Test fun aSendWithNoRecipientStillQuotesTheMessage() {
        val q = MessageQuotes.of("send_message", """{"body":"Hello"}""")!!
        assertNull(q.to)
        assertEquals("Hello", q.shown)
    }

    @Test fun aToolThatDoesNotSendQuotesNothing() {
        assertNull(MessageQuotes.of("write_note", """{"content":"A note","path":"Inbox/a.md"}"""))
        assertNull(MessageQuotes.of("bash", """{"command":"ls"}"""))
    }

    @Test fun anythingUnreadableQuotesNothing() {
        assertNull(MessageQuotes.of(null, send))
        assertNull(MessageQuotes.of("send_message", null))
        assertNull(MessageQuotes.of("send_message", ""))
        assertNull(MessageQuotes.of("send_message", "not json at all"))
        assertNull(MessageQuotes.of("send_message", """{"to":"x@example.com"}"""))
        assertNull(MessageQuotes.of("send_message", """{"body":"  \n \n "}"""))
    }

    @Test fun theCardForASendCarriesTheQuote() {
        val item = example.hq.spike.data.HqClient.InboxItem(
            "val_1", "action_needed", "Send a message to the supplier", "HQ wants to run send_message", "pending", "2026-10-21T12:00:00+00:00", null, null, null, listOf("approve", "reject"),
            approval = example.hq.spike.data.HqClient.ApprovalFacts("send_message", send, loses = false, verb = null, threadId = "th-1"),
        )
        val card = InboxWords.card(item)
        assertEquals("supplier@example.com", card.sends?.to)
        assertEquals(2, card.sends?.lines?.size)
        // A request with no message in it keeps the plain card.
        assertNull(InboxWords.card(item.copy(approval = item.approval!!.copy(tool = "bash", args = "{\"command\":\"ls\"}"))).sends)
    }

    // ---------------------------------------------------------------- the card and the stub

    private fun card(id: String = "a1", title: String = "Send a message to the supplier", sends: MessageQuote? = null) =
        InboxCard(id, CardKind.Approval, title, "HQ wants to run send_message", "", "2025-01-01T00:00:00Z", CardIcon.Info, null, true, "Allow", null, "", "pending", threadId = "th-1", sends = sends)

    private val quote = MessageQuote("supplier@example.com", listOf("Hi, can you confirm the delivery cost?", "Thank you."), more = false)

    private fun showNeeds(cards: List<InboxCard>, layerOpen: Boolean, actions: InboxActions = InboxActions()) {
        rule.setContent { HqTheme { CompositionLocalProvider(LocalNeedsLayerOpen provides layerOpen) { ChatNeeds(cards, InboxUi(loaded = true, needs = cards), actions) } } }
    }

    @Test fun theCardQuotesTheMessageNotTheToolCall() {
        showNeeds(listOf(card(sends = quote)), layerOpen = false)
        rule.onNodeWithText("To supplier@example.com").assertIsDisplayed()
        rule.onNodeWithText("“Hi, can you confirm the delivery cost?\nThank you.”").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithText("HQ wants to run send_message").fetchSemanticsNodes().size)
    }

    @Test fun aCardWithNoMessageKeepsItsOwnWords() {
        showNeeds(listOf(card()), layerOpen = false)
        rule.onNodeWithText("HQ wants to run send_message").assertIsDisplayed()
    }

    @Test fun inTheThreadTheRequestHasOneLiveAllowOnce() {
        var allowed = 0
        showNeeds(listOf(card(sends = quote)), layerOpen = false, InboxActions(onAllow = { allowed++ }))
        assertEquals(1, rule.onAllNodesWithText("Allow once").fetchSemanticsNodes().size)
        rule.onNodeWithText("Allow once").performClick()
        assertEquals(1, allowed)
    }

    @Test fun whileNeedsYouIsOpenTheThreadShowsAStubAndNoSecondAllowOnce() {
        showNeeds(listOf(card(sends = quote)), layerOpen = true)
        rule.onNodeWithText("Waiting in Needs you").assertIsDisplayed()
        rule.onNodeWithText("Send a message to the supplier").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithText("Allow once").fetchSemanticsNodes().size)
        assertEquals(0, rule.onAllNodesWithText("Decline").fetchSemanticsNodes().size)
    }

    @Test fun theLayerShowsTheLiveCardWhileTheThreadShowsTheStub() {
        val cards = listOf(card(sends = quote))
        rule.setContent {
            HqTheme {
                CompositionLocalProvider(LocalNeedsLayerOpen provides true) {
                    androidx.compose.foundation.layout.Column {
                        ChatNeeds(cards, InboxUi(loaded = true, needs = cards), InboxActions())
                        InboxScreen(InboxUi(loaded = true, needs = cards), InboxActions(), onTakeLook = {})
                    }
                }
            }
        }
        // The stub in the thread and the card in the layer: exactly one button to answer with on the screen.
        assertEquals(1, rule.onAllNodesWithText("Allow once").fetchSemanticsNodes().size)
        assertEquals(1, rule.onAllNodesWithText("Waiting in Needs you").fetchSemanticsNodes().size)
    }
}
