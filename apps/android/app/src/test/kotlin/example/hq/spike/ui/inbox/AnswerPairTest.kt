package example.hq.spike.ui.inbox

import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import example.hq.spike.ui.theme.HqTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** One pair of answers for every request, in the Inbox and on Helpers: Decline first, and never a word cut at a large text size. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = "en-w360dp-h800dp-xxhdpi")
class AnswerPairTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private var said = ""

    private fun show(fontScale: Float, sending: Boolean = false) = rule.setContent {
        CompositionLocalProvider(LocalDensity provides Density(LocalDensity.current.density, fontScale)) {
            HqTheme { Box(Modifier.width(296.dp)) { AnswerPair("Allow once", enabled = !sending, sending = sending, onDecline = { said += "no" }, onAllow = { said += "yes" }) } }
        }
    }

    @Test fun theNoComesFirstOnOneLine() {
        show(1f)
        val no = rule.onNodeWithText("Decline").getUnclippedBoundsInRoot()
        val yes = rule.onNodeWithText("Allow once").getUnclippedBoundsInRoot()
        assertTrue(no.right <= yes.left)
        assertEquals(no.top, yes.top)
        rule.onNodeWithText("Decline").performClick()
        rule.onNodeWithText("Allow once").performClick()
        assertEquals("noyes", said)
    }

    @Test fun largeTextGivesEachAnswerItsOwnLine() {
        show(1.6f)
        val no = rule.onNodeWithText("Decline").getUnclippedBoundsInRoot()
        val yes = rule.onNodeWithText("Allow once").getUnclippedBoundsInRoot()
        assertTrue(no.bottom <= yes.top)
    }

    @Test fun whileTheAnswerIsOnItsWayNeitherCanBeTapped() {
        show(1f, sending = true)
        rule.onNodeWithText("Answering…").assertIsNotEnabled()
        rule.onNodeWithText("Decline").assertIsNotEnabled()
    }
}
