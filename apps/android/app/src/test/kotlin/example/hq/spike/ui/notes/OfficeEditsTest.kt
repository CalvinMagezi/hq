package example.hq.spike.ui.notes

import androidx.activity.ComponentActivity
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import example.hq.spike.data.HqUnavailable
import example.hq.spike.ui.shell.rememberLeaveTyped
import example.hq.spike.ui.theme.HqTheme
import java.io.IOException
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** Editing slides, blocks, sheets and comments: what was typed stays, what was shown stays, and a failure says which kind it was. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w390dp-h844dp-xxhdpi")
class OfficeEditsTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()
    private var left = 0

    @Test fun aFailedSecondReadKeepsWhatIsOnTheScreen() {
        val shown = Result.success("deck")
        val failed = Result.failure<String>(IOException())
        assertEquals(shown, keepShown(shown, failed))
        assertEquals(failed, keepShown(null, failed))
        assertEquals(Result.success("new"), keepShown(shown, Result.success("new")))
        assertEquals(Result.success("new"), keepShown(failed, Result.success("new")))
    }

    @Test fun aFailedEditSaysWhetherHqWasReached() {
        fun said(e: Throwable) = editProblem(e, "offline", "refused")
        assertEquals("offline", said(HqUnavailable("no route")))
        assertEquals("That is two blocks.", said(HqUnavailable("HTTP 422", status = 422, serverMessage = "That is two blocks.")))
        assertEquals("refused", said(HqUnavailable("HTTP 409", status = 409)))
        assertEquals("refused", said(IllegalStateException()))
    }

    // No text field here: one inside a dialog never comes to rest on Robolectric, so the box is a dialog that says whether it was typed in.
    private fun box(typed: Boolean, busy: Boolean = false) = rule.setContent {
        HqTheme {
            val leave = rememberLeaveTyped(typed, busy) { left++ }
            AlertDialog(onDismissRequest = leave, confirmButton = {}, dismissButton = { TextButton(leave) { Text("Cancel") } })
        }
    }

    @Test fun cancelAsksBeforeTypedWordsAreLost() {
        box(typed = true)
        rule.onNodeWithText("Cancel").performClick()
        rule.onNodeWithText("Discard what you wrote?").assertIsDisplayed()
        rule.onNodeWithText("Keep editing").performClick()
        rule.onNodeWithText("Discard what you wrote?").assertDoesNotExist()
        assertEquals(0, left)
        rule.onNodeWithText("Cancel").performClick()
        rule.onNodeWithText("Discard").performClick()
        assertEquals(1, left)
    }

    @Test fun cancelWithNothingTypedJustLeaves() {
        box(typed = false)
        rule.onNodeWithText("Cancel").performClick()
        assertEquals(1, left)
    }

    @Test fun aBoxWaitingForHqStaysOpen() {
        box(typed = true, busy = true)
        rule.onNodeWithText("Cancel").performClick()
        rule.onNodeWithText("Discard what you wrote?").assertDoesNotExist()
        assertEquals(0, left)
    }

    @Test fun commentsThatCouldNotBeReadOfferAnotherTry() {
        var asked = 0
        rule.setContent { HqTheme { CommentsList(Result.failure(IOException()), Modifier, onTryAgain = { asked++ }) {} } }
        rule.onNodeWithText("Try again").performClick()
        assertEquals(1, asked)
    }
}
