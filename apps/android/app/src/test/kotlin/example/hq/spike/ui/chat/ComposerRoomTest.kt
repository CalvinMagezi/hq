package example.hq.spike.ui.chat

import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.requestFocus
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.width
import example.hq.spike.ui.theme.HqTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** The message box has room for what is written in it, and nothing around it is pushed off a narrow phone by large text. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w360dp-h760dp-xhdpi")
class ComposerRoomTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private var state by mutableStateOf(ChatUiState())

    private fun show(first: ChatUiState, fontScale: Float = 1f) {
        state = first
        rule.setContent {
            CompositionLocalProvider(LocalDensity provides Density(LocalDensity.current.density, fontScale)) {
                HqTheme { Composer(state, ChatActions(onDraft = { state = state.copy(draft = it) })) }
            }
        }
    }

    private val box get() = rule.onNode(hasSetTextAction())
    private fun boxWidth(): Dp = box.getUnclippedBoundsInRoot().width
    private fun sendCorner() = rule.onNodeWithContentDescription("Send").getUnclippedBoundsInRoot().let { it.right to it.bottom }

    @Test fun aSecondLineGivesTheBoxTheWholeWidthAndKeepsTheKeyboard() {
        show(ChatUiState(threadId = "m", draft = "Hi"))
        box.requestFocus()
        val beside = boxWidth()
        val send = sendCorner()
        rule.runOnIdle { state = state.copy(draft = "Can you look at the backup first and tell me what failed") }
        rule.waitForIdle()
        assertTrue("$beside then ${boxWidth()}", boxWidth() > 290.dp && beside < 170.dp)
        box.assertIsFocused()
        assertEquals("Send keeps its right edge", send.first, sendCorner().first)
        // Taking words back does not make it jump; an empty box goes back beside the buttons.
        rule.runOnIdle { state = state.copy(draft = "Can") }
        rule.waitForIdle()
        assertTrue(boxWidth() > 290.dp)
        rule.runOnIdle { state = state.copy(draft = "") }
        rule.waitForIdle()
        assertTrue("${boxWidth()}", boxWidth() < 230.dp)
    }

    @Test fun aFailedUploadIsOneRowHigh() {
        show(ChatUiState(files = listOf(PendingFile("f", "", "photo.jpg", 2_000_000, "image/jpeg", FileStatus.Failed, FileError.UploadFailed))))
        val name = rule.onNodeWithText("photo.jpg", useUnmergedTree = true).getUnclippedBoundsInRoot()
        val retry = rule.onNodeWithText("Try again", useUnmergedTree = true).getUnclippedBoundsInRoot()
        assertTrue("$name $retry", retry.bottom - name.top < 48.dp)
    }

    @Test fun bothChoicesForAKeyShowAtLargeText() {
        show(ChatUiState(threadId = "m", draft = "my key is sk-or-v1-" + "0123456789abcdef".repeat(4)), fontScale = 1.6f)
        val edge = rule.onRoot().getUnclippedBoundsInRoot().right
        val send = rule.onNodeWithText("Send anyway")
        send.assertIsDisplayed()
        assertTrue(send.getUnclippedBoundsInRoot().right <= edge)
    }

    @Test fun aSuggestionKeepsItsTickAndCrossAtLargeText() {
        rule.setContent {
            CompositionLocalProvider(LocalDensity provides Density(LocalDensity.current.density, 1.6f)) {
                HqTheme { NowSlot(listOf(NowSuggestion("a", "now_matter", "Decide on the coffee supplier contract", "x")), {}, { _, _ -> }) }
            }
        }
        val edge = rule.onRoot().getUnclippedBoundsInRoot().right
        val cross = rule.onNodeWithText("×", useUnmergedTree = true).getUnclippedBoundsInRoot()
        assertTrue("$cross in $edge", cross.right <= edge && cross.width > 4.dp)
    }
}
