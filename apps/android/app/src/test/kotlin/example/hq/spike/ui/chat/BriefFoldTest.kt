package example.hq.spike.ui.chat

import android.content.Context
import androidx.activity.ComponentActivity
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import example.hq.spike.ui.theme.HqTheme
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w360dp-h740dp-night-xhdpi")
class BriefFoldTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private val brief = Brief("brf_1", "morning", "3 need you, 2 helpers finished", listOf(BriefGroup("needs_you", listOf(BriefRow("a", "1 request", null)), 0)))

    @Test fun aTapOnTheTopFoldsTheCardToItsHeadlineAndAnotherBringsItBack() {
        var state by mutableStateOf(ChatUiState(connected = true, brief = brief))
        rule.setContent { HqTheme { BriefSlot(state, BriefActions(onFold = { state = state.copy(briefFolded = !state.briefFolded) })) } }
        rule.onNodeWithText("1 request").assertIsDisplayed()

        rule.onNodeWithText("Today").performClick()
        rule.onNodeWithText(brief.headline).assertIsDisplayed()
        for (gone in listOf("Today", "1 request", "Got it", "Details", "Skip today")) rule.onAllNodesWithText(gone).assertCountEquals(0)

        rule.onNodeWithText(brief.headline).performClick()
        rule.onNodeWithText("1 request").assertIsDisplayed()
        rule.onNodeWithText("Skip today").assertIsDisplayed()
    }

    @Test fun theChoiceIsKeptOnThePhone() {
        val prefs = rule.activity.getSharedPreferences(BriefFoldStore.PREFS, Context.MODE_PRIVATE)
        assertFalse(BriefFoldStore(prefs).read())
        BriefFoldStore(prefs).write(true)
        assertTrue(BriefFoldStore(prefs).read())
        BriefFoldStore(prefs).write(false)
        assertFalse(BriefFoldStore(prefs).read())
    }
}
