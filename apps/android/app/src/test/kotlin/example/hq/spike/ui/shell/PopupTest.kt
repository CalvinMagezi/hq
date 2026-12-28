package example.hq.spike.ui.shell

import androidx.activity.ComponentActivity
import androidx.compose.material3.Text
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import example.hq.spike.ui.inbox.PrimaryButton
import example.hq.spike.ui.theme.HqTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** A phone held sideways: less height than the popups that sat at a fixed distance from the top needed. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w740dp-h320dp-land-xxhdpi")
class PopupTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private var back = 0
    private var outside = 0
    private var pressed = 0

    private fun show(lines: Int) {
        rule.setContent {
            HqTheme {
                Popup(onBack = { back++ }, onOutside = { outside++ }) {
                    repeat(lines) { Text("Line $it") }
                    PrimaryButton("Save", onClick = { pressed++ })
                }
            }
        }
        rule.waitForIdle()
    }

    @Test fun aShortPopupShowsItsButtonOnAShortScreen() {
        show(lines = 2)
        rule.onNodeWithText("Save").assertIsDisplayed().performClick()
        assertEquals(1, pressed)
    }

    @Test fun aPopupTallerThanTheScreenScrollsToItsButton() {
        show(lines = 40)
        rule.onNodeWithText("Save").performScrollTo().assertIsDisplayed().performClick()
        assertEquals(1, pressed)
        assertEquals(0, outside)
    }

    @Test fun aTapOnTheBoxIsNotATapOutsideIt() {
        show(lines = 2)
        rule.onNodeWithText("Line 0").performClick()
        assertEquals(0, outside)
        assertEquals(0, back)
    }
}
