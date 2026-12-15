package example.hq.spike.ui.notes

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import example.hq.spike.ui.chat.AskReply
import example.hq.spike.ui.chat.NoteAskCard
import example.hq.spike.ui.theme.HqTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** The Ask HQ field at the foot of a note, and the card that shows the answer. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w390dp-h844dp-xxhdpi")
class NoteAskDockTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @org.junit.Before fun english() = java.util.Locale.setDefault(java.util.Locale.ENGLISH)

    private fun show(card: NoteAskCard? = null, asked: MutableList<String> = mutableListOf(), onOpenChat: () -> Unit = {}, collapsed: Boolean = false) {
        rule.setContent { HqTheme { NoteAskDock(card, { asked += it }, onOpenChat, collapsed) } }
    }

    @Test fun theFieldNamesTheNote() {
        show()
        rule.onNodeWithText("Ask HQ about this note").assertIsDisplayed()
    }

    @Test fun typingAndSendingAsksTheQuestionAndClearsTheField() {
        val asked = mutableListOf<String>()
        show(asked = asked)
        rule.onNodeWithText("Ask HQ about this note").performTextInput("  Who is the supplier?  ")
        rule.onNodeWithContentDescription("Send").performClick()
        assertEquals(listOf("Who is the supplier?"), asked)
        rule.onNodeWithText("Ask HQ about this note").assertIsDisplayed()
    }

    @Test fun sendDoesNothingWhileTheFieldIsEmpty() {
        val asked = mutableListOf<String>()
        show(asked = asked)
        rule.onNodeWithContentDescription("Send").performClick()
        assertEquals(emptyList<String>(), asked)
    }

    @Test fun aShortQuestionIsOneTap() {
        val asked = mutableListOf<String>()
        show(asked = asked)
        rule.onNodeWithText("Summarize").performClick()
        rule.onNodeWithText("What next?").performClick()
        rule.onNodeWithText("Draft a reply").performClick()
        assertEquals(listOf("Summarize", "What next?", "Draft a reply"), asked)
    }

    @Test fun withNothingAskedThereIsNoCard() {
        show()
        assertEquals(0, rule.onAllNodesWithText("You asked").fetchSemanticsNodes().size)
    }

    @Test fun theCardSaysWhatWasAskedAndQuotesTheAnswer() {
        var opened = 0
        show(NoteAskCard("a.md", "Summarize", AskReply.Answered("The new quote is lower per unit.")), onOpenChat = { opened++ })
        rule.onNodeWithText("You asked").assertIsDisplayed()
        // The chip and the card both say Summarize.
        assertEquals(2, rule.onAllNodesWithText("Summarize").fetchSemanticsNodes().size)
        rule.onNodeWithText("The new quote is lower per unit.").assertIsDisplayed()
        rule.onNodeWithText("Open in chat").performClick()
        assertEquals(1, opened)
    }

    @Test fun aQuestionThatNeverLeftThePhoneSaysSoInsteadOfWaiting() {
        show(NoteAskCard("a.md", "Summarize", AskReply.NotSent))
        rule.onNodeWithText("HQ could not be reached, so the question was not sent.").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithText("HQ is answering. This will show here when it is done.").fetchSemanticsNodes().size)
        rule.onNodeWithText("Open in chat").assertIsDisplayed()
    }

    @Test fun whileHqIsStillAnsweringTheCardSaysSo() {
        show(NoteAskCard("a.md", "Summarize", AskReply.Waiting))
        rule.onNodeWithText("HQ is answering. This will show here when it is done.").assertIsDisplayed()
        rule.onNodeWithText("Open in chat").assertIsDisplayed()
    }

    @Test fun readingDownStepsTheWholeDockAside() {
        show(collapsed = true)
        assertEquals(0, rule.onAllNodesWithText("Summarize").fetchSemanticsNodes().size)
        assertEquals(0, rule.onAllNodesWithText("Ask HQ about this note").fetchSemanticsNodes().size)
    }

    @Test fun aQuestionStillWaitingForItsAnswerKeepsTheDockWhileReading() {
        show(NoteAskCard("a.md", "Summarize", AskReply.Waiting), collapsed = true)
        rule.onNodeWithText("You asked").assertIsDisplayed()
        rule.onNodeWithText("Ask HQ about this note").assertIsDisplayed()
    }

    @Test fun aDraftIsNeverHiddenByScrolling() {
        val collapsed = androidx.compose.runtime.mutableStateOf(false)
        rule.setContent { HqTheme { NoteAskDock(null, {}, {}, collapsed.value) } }
        rule.onNodeWithText("Ask HQ about this note").performTextInput("Who signed it")
        rule.runOnIdle { collapsed.value = true }
        rule.onNodeWithText("Who signed it").assertIsDisplayed()
    }
}
