package example.hq.spike.ui.shell

import androidx.activity.ComponentActivity
import androidx.compose.material3.Text
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipe
import example.hq.spike.ui.theme.HqTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** The Needs-you layer rises, follows a pull on its handle, and goes before the shell stops drawing it. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = "w390dp-h844dp-xxhdpi")
class NeedsLayerMotionTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private fun layers() = rule.onAllNodes(hasTestTag("needs-layer"), useUnmergedTree = true).fetchSemanticsNodes().size

    @Test fun aFastPullDownOnTheHandleClosesTheLayer() {
        rule.setContent { HqTheme { HqShell(needs = 2) { place -> Text("page $place") } } }
        rule.onNodeWithText("2 need you").performClick()
        rule.onNodeWithTag("needs-layer").assertIsDisplayed()
        rule.onNodeWithTag("needs-handle", useUnmergedTree = true).performTouchInput {
            swipe(Offset(centerX, 4f), Offset(centerX, 1_500f), durationMillis = 80)
        }
        rule.waitForIdle()
        assertEquals(0, layers())
    }

    @Test fun aShortSlowPullSpringsBackAndTheLayerStays() {
        rule.setContent { HqTheme { HqShell(needs = 2) { place -> Text("page $place") } } }
        rule.onNodeWithText("2 need you").performClick()
        rule.onNodeWithTag("needs-handle", useUnmergedTree = true).performTouchInput {
            swipe(Offset(centerX, 4f), Offset(centerX, 40f), durationMillis = 900)
        }
        rule.waitForIdle()
        assertEquals(1, layers())
        rule.onNodeWithTag("needs-layer").assertIsDisplayed()
    }

    @Test fun theScrimStillPutsTheLayerAway() {
        rule.setContent { HqTheme { HqShell(needs = 2) { place -> Text("page $place") } } }
        rule.onNodeWithText("2 need you").performClick()
        rule.onNodeWithTag("needs-layer").performTouchInput { click(Offset(20f, 20f)) }
        rule.waitForIdle()
        assertEquals(0, layers())
    }
}
