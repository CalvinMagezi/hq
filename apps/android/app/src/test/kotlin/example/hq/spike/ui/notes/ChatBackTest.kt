package example.hq.spike.ui.notes

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import example.hq.spike.ui.chat.AskReply
import example.hq.spike.ui.chat.NoteAskCard
import example.hq.spike.ui.chat.NoteSheet
import example.hq.spike.ui.theme.HqTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** A note the chat opened says Chat on its bar and takes a question at its foot; a note opened anywhere else does neither of the first. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w390dp-h844dp-xxhdpi")
class ChatBackTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @org.junit.Before fun english() = java.util.Locale.setDefault(java.util.Locale.ENGLISH)

    private val path = "Projects/Supplier quotes/Quote.md"
    private val note = NoteSheet(path, "Quote", "Projects › Supplier quotes", "The new quote is lower per unit.", truncated = false, savedAge = null)

    private fun open(fromChat: Boolean, extra: List<NotesRoute> = emptyList()) = NotesUi(
        loaded = true, stack = listOf(NotesRoute.Reader(path)) + extra, fromChat = fromChat, reader = ReaderPhase.Ready(note, edited = ""),
    )

    private fun show(ui: NotesUi, actions: NotesActions = NotesActions(), ask: NoteAskHooks = NoteAskHooks()) {
        rule.setContent { HqTheme { NotesOverlays(ui, actions, ask) { } } }
    }

    @Test fun onlyTheFirstPageOfANoteTheChatOpenedOffersTheWayBack() {
        assertTrue(open(fromChat = true).chatBack)
        assertFalse(open(fromChat = false).chatBack)
        assertFalse(open(fromChat = true, extra = listOf(NotesRoute.Reader("Other.md"))).chatBack)
        assertFalse(open(fromChat = true).copy(stack = listOf(NotesRoute.Folder("Projects"))).chatBack)
    }

    @Test fun aNoteTheChatOpenedHasAChatButtonThatGoesBack() {
        var back = 0
        show(open(fromChat = true), NotesActions(onBack = { back++ }))
        rule.onNodeWithText("Chat").assertIsDisplayed()
        rule.onNodeWithContentDescription("Back to chat").performClick()
        assertEquals(1, back)
    }

    @Test fun aNoteOpenedFromTheVaultHasOnlyTheArrow() {
        show(open(fromChat = false))
        assertEquals(0, rule.onAllNodesWithContentDescription("Back to chat").fetchSemanticsNodes().size)
        rule.onNodeWithContentDescription("Back").assertIsDisplayed()
    }

    @Test fun theFieldAtTheFootAsksAboutThisNote() {
        val asked = mutableListOf<Triple<String, String, String>>()
        show(open(fromChat = true), ask = NoteAskHooks(onAsk = { p, t, q -> asked += Triple(p, t, q) }))
        rule.onNodeWithText("Ask HQ about this note").assertIsDisplayed()
        rule.onNodeWithText("Summarize").performClick()
        assertEquals(listOf(Triple(path, "Quote", "Summarize")), asked)
    }

    @Test fun theAnswerCardShowsOnlyOnTheNoteItWasAskedOn() {
        val card = NoteAskCard(path, "Summarize", AskReply.Answered("It is lower."))
        // Another note's question sits in the same list; this page picks its own.
        show(open(fromChat = true), ask = NoteAskHooks(cards = listOf(NoteAskCard("Other.md", "Who signed this off?", AskReply.Waiting), card)))
        rule.onNodeWithText("You asked").assertIsDisplayed()
        rule.onNodeWithText("It is lower.").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithText("Who signed this off?").fetchSemanticsNodes().size)
    }

    @Test fun aCardAskedOnAnotherNoteIsNotShown() {
        show(open(fromChat = true), ask = NoteAskHooks(cards = listOf(NoteAskCard("Other.md", "Summarize", AskReply.Waiting))))
        assertEquals(0, rule.onAllNodesWithText("You asked").fetchSemanticsNodes().size)
    }
}
