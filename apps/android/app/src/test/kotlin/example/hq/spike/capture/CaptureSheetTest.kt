package example.hq.spike.capture

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextClearance
import androidx.compose.ui.test.performTextInput
import androidx.core.graphics.Insets
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import example.hq.spike.ui.theme.HqTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** Leaving the Capture sheet with words in it, and the one box of its Chat side. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w390dp-h844dp-xxhdpi")
class CaptureSheetTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()
    private var closed = 0

    private fun sheet(mode: CaptureMode, subject: String? = null, text: String? = null) =
        rule.setContent { HqTheme { CaptureSheet(mode, subject, text, listOf("Notebooks/Inbox"), false, onClose = { closed++ }, onSave = { _, _ -> }) } }

    private fun back() {
        // What was typed must have reached the sheet first, as it has by the time a finger gets to Back.
        rule.waitForIdle()
        rule.runOnUiThread { rule.activity.onBackPressedDispatcher.onBackPressed() }
        rule.waitForIdle()
    }

    @Test fun backAsksBeforeTypedWordsAreLost() {
        sheet(CaptureMode.Note)
        rule.onAllNodes(hasSetTextAction())[1].performTextInput("A thought")
        back()
        rule.onNodeWithText("Discard what you wrote?").assertIsDisplayed()
        rule.onNodeWithText("Keep editing").performClick()
        rule.onNodeWithText("A thought").assertIsDisplayed()
        assertEquals(0, closed)
        back()
        rule.onNodeWithText("Discard").performClick()
        assertEquals(1, closed)
    }

    @Test fun backWithNothingTypedJustCloses() {
        sheet(CaptureMode.Note)
        back()
        assertEquals(1, closed)
    }

    @Test fun theChatBoxShowsWhatWillBeSentAndCanBeEmptied() {
        sheet(CaptureMode.Chat, "Dairy books", "https://example.com/books")
        rule.onNode(hasSetTextAction() and hasText("Dairy books\n\nhttps://example.com/books")).performTextClearance()
        rule.onNode(hasSetTextAction()).assert(hasText(""))
        assertEquals(0, rule.onAllNodes(hasSetTextAction() and hasText("Dairy books", substring = true)).fetchSemanticsNodes().size)
    }

    @Test fun theTasksWidgetDrawsOnlyRowsThatFit() {
        assertEquals(3, Widgets.rowsThatFit(0, 1f))
        assertEquals(3, Widgets.rowsThatFit(180, 1f))
        assertEquals(2, Widgets.rowsThatFit(130, 1f))
        assertEquals(1, Widgets.rowsThatFit(130, 1.6f))
        assertEquals(1, Widgets.rowsThatFit(40, 1f))
    }

    @Test fun aSheetFullOfWordsStopsBelowTheStatusBar() {
        sheet(CaptureMode.Note, "Dairy books", List(200) { "A line of the page that was shared." }.joinToString("\n"))
        val bar = 96
        rule.runOnUiThread {
            ViewCompat.dispatchApplyWindowInsets(rule.activity.window.decorView, WindowInsetsCompat.Builder().setInsets(WindowInsetsCompat.Type.statusBars(), Insets.of(0, bar, 0, 0)).build())
        }
        rule.waitForIdle()
        assertTrue(rule.onNodeWithText("Capture").fetchSemanticsNode().boundsInRoot.top >= bar)
    }
}
