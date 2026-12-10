package example.hq.spike.ui.inbox

import androidx.activity.ComponentActivity
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** The Needs-you sheet opens on Needs: closing it puts the tab back, and a turn of the phone does not count as closing. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w390dp-h800dp-xxhdpi")
class NeedsTabOnCloseTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test fun closingTheSheetSaysSoOnce() {
        var open by mutableStateOf(true)
        var closed = 0
        rule.setContent { if (open) NeedsTabOnClose { closed++ } }
        rule.runOnIdle { assertEquals(0, closed) }
        rule.runOnIdle { open = false }
        rule.runOnIdle { assertEquals(1, closed) }
    }

    @Test fun anOpenSheetSaysNothing() {
        var closed = 0
        rule.setContent { NeedsTabOnClose { closed++ } }
        rule.waitForIdle()
        assertEquals(0, closed)
    }
}
