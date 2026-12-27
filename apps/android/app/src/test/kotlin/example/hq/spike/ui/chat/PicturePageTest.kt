package example.hq.spike.ui.chat

import android.graphics.Bitmap
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.doubleClick
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.pinch
import example.hq.spike.ui.theme.HqTheme
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** The full-screen picture answers a double tap and a pinch. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = "w360dp-h780dp-xhdpi")
class PicturePageTest {
    @get:Rule val rule = createComposeRule()

    private fun zoomed(words: String) = rule.onNodeWithTag(PICTURE_TAG).assert(SemanticsMatcher.expectValue(SemanticsProperties.StateDescription, words))

    private fun show() {
        rule.setContent { HqTheme { Zoomable(Bitmap.createBitmap(1440, 900, Bitmap.Config.ARGB_8888), "A mind map") } }
    }

    @Test fun aDoubleTapZoomsInAndBack() {
        show()
        zoomed("100%")
        rule.onNodeWithTag(PICTURE_TAG).performTouchInput { doubleClick(center) }
        // A wide drawing on a tall screen goes to the height of the screen, 3.47 times here.
        zoomed("347%")
        rule.onNodeWithTag(PICTURE_TAG).performTouchInput { doubleClick(center) }
        zoomed("100%")
    }

    @Test fun aPinchZooms() {
        show()
        rule.onNodeWithTag(PICTURE_TAG).performTouchInput {
            pinch(center.copy(x = center.x - 50f), center.copy(x = center.x - 200f), center.copy(x = center.x + 50f), center.copy(x = center.x + 200f))
        }
        rule.onNodeWithTag(PICTURE_TAG).assert(SemanticsMatcher("zoomed in") { it.config[SemanticsProperties.StateDescription] != "100%" })
    }
}
