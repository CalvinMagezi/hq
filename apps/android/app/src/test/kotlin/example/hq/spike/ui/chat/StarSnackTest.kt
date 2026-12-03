package example.hq.spike.ui.chat

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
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

/** The line after a star: where the message went, a way to the Shelf, and Undo. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w390dp-h844dp-xxhdpi")
class StarSnackTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @org.junit.Before fun english() = java.util.Locale.setDefault(java.util.Locale.ENGLISH)

    private fun show(onShelf: () -> Unit = {}, onUndo: () -> Unit = {}) {
        rule.setContent { HqTheme { StarSnackRow("Saved to Starred messages", "Open", "Undo", onShelf, onUndo) } }
    }

    @Test fun theLineSaysWhereTheMessageWent() {
        show()
        rule.onNodeWithText("Saved to Starred messages").assertIsDisplayed()
    }

    @Test fun openTakesYouToTheShelfAndLeavesTheStarAlone() {
        var shelf = 0
        var undone = 0
        show(onShelf = { shelf++ }, onUndo = { undone++ })
        rule.onNodeWithTag("open-shelf").performClick()
        assertEquals(1, shelf)
        assertEquals(0, undone)
    }

    @Test fun undoTakesTheStarOff() {
        var shelf = 0
        var undone = 0
        show(onShelf = { shelf++ }, onUndo = { undone++ })
        rule.onNodeWithTag("undo").performClick()
        assertEquals(1, undone)
        assertEquals(0, shelf)
    }
}
