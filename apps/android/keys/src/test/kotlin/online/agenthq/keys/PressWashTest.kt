package online.agenthq.keys

import android.graphics.Bitmap
import android.graphics.Canvas
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.LocalIndication
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performTouchInput
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class PressWashTest {
    @get:Rule val compose = createEmptyComposeRule()

    private fun colour(activity: ComponentActivity): Int {
        compose.waitForIdle()
        val view = activity.window.decorView
        val picture = Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)
        view.draw(Canvas(picture))
        return picture.getPixel(view.width / 2, view.height / 2)
    }

    @Test fun aFingerDownCanBeSeenAndGoesAgain() {
        Robolectric.buildActivity(ComponentActivity::class.java).use { controller ->
            val activity = controller.setup().get()
            activity.setContent {
                CompositionLocalProvider(LocalIndication provides PressWash) {
                    Box(Modifier.fillMaxSize().background(Color.Black).testTag("button").clickable {})
                }
            }
            val rest = colour(activity)
            compose.onNodeWithTag("button").performTouchInput { down(center) }
            assertNotEquals(rest, colour(activity))
            compose.onNodeWithTag("button").performTouchInput { up() }
            compose.mainClock.advanceTimeBy(500)
            assertEquals(rest, colour(activity))
        }
    }
}
