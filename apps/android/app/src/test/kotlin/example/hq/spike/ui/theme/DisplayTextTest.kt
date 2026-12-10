package example.hq.spike.ui.theme

import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Column
import androidx.compose.material3.Text
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** The two small helpers every long screen leans on: codes that stop growing at a limit, and titles TalkBack can jump to. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = "w390dp-h800dp-xxhdpi")
class DisplayTextTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    /** The size of a 40 dp code, in dp, once the phone's text size is [fontScale]. */
    private fun codeDp(fontScale: Float): Float {
        var dp = 0f
        rule.setContent {
            CompositionLocalProvider(LocalDensity provides Density(2f, fontScale)) {
                with(LocalDensity.current) { dp = codeSize(40).toPx() / density }
            }
        }
        rule.waitForIdle()
        return dp
    }

    @Test fun aCodeIsItsDesignedSizeAtNormalTextSize() {
        assertEquals(40f, codeDp(1f), 0.5f)
    }

    @Test fun aCodeGrowsWithTheTextSizeButStopsBeforeItCannotFitOneLine() {
        val large = codeDp(1.3f)
        assertTrue("at 1.3x the code is $large dp", large > 40f)
    }

    @Test fun aCodeDoesNotKeepGrowingAtTheLargestTextSize() {
        val largest = codeDp(2f)
        assertTrue("at 2x the code is $largest dp, over the cap", largest <= 40f * 1.35f)
    }

    @Test fun aTitleMarkedAsHeadingIsOneToTalkBack() {
        rule.setContent { Column { Text("Settings", Modifier.asHeading()); Text("Plain") } }
        rule.onNodeWithText("Settings").assert(SemanticsMatcher.keyIsDefined(SemanticsProperties.Heading))
        rule.onNode(hasText("Plain")).assert(SemanticsMatcher.keyNotDefined(SemanticsProperties.Heading))
    }
}
