package example.hq.spike.ui.chat

import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.height
import androidx.compose.material3.Text
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.unit.dp
import example.hq.spike.ui.theme.HqTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w360dp-h760dp-xhdpi")
class SlotOverBoxTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private val state = ChatUiState(threadId = "m", messages = listOf(UiMessage("1", Speaker.Reply, "Two things are left.")))

    private fun show(needs: @androidx.compose.runtime.Composable () -> Unit) =
        rule.setContent { HqTheme { ChatScreen(state, ChatActions(), needs = needs, hasNeeds = true) } }

    @Test fun aRequestTallerThanTheScreenLeavesTheBoxAndCanBeScrolledToItsButtons() {
        var allowed = 0
        show {
            Text("Long command", Modifier.height(900.dp))
            androidx.compose.material3.TextButton({ allowed++ }) { Text("Allow once") }
        }
        rule.onNodeWithText("Message HQ").assertIsDisplayed()
        rule.onNodeWithText("Long command").assertIsDisplayed()
        rule.onNodeWithText("Allow once").performScrollTo().performClick()
        assertEquals(1, allowed)
    }

    @Test fun aShortRequestIsAsTallAsItIs() {
        show { Text("Short") }
        rule.onNodeWithText("Short").assertIsDisplayed()
        rule.onNodeWithText("Two things are left.").assertIsDisplayed()
    }

    @Test fun theSlotGetsWhatTheBoxAndAStripOfTheChatLeave() {
        assertEquals(460, SlotRoom.of(space = 600, box = 100, peek = 40))
        // The keyboard is up: the strip gives way before the slot is squeezed to nothing.
        assertEquals(25, SlotRoom.of(space = 150, box = 100, peek = 40))
        assertEquals(0, SlotRoom.of(space = 80, box = 100, peek = 40))
    }
}
