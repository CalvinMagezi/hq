package example.hq.spike.ui.shell

import androidx.activity.ComponentActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.click
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeDown
import androidx.compose.ui.unit.dp
import example.hq.spike.ui.theme.HqTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** A sheet on [sheetDrag]: it comes up, follows a finger down, settles by distance and speed, and closes by scrim, Back or a pull on its list. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = "w390dp-h800dp-xxhdpi")
class DragSheetTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()
    private var closed = 0
    private var state: SheetDragState? = null

    private fun show(scrolling: Boolean = false) = rule.setContent {
        HqTheme {
            val drag = rememberSheetDrag { closed++ }
            state = drag
            SheetBackHandler(drag)
            Box(Modifier.fillMaxSize()) {
                SheetScrim(drag)
                Column(Modifier.align(Alignment.BottomCenter).fillMaxWidth().height(400.dp).sheetDrag(drag).testTag("sheet").background(Color.White)) {
                    if (scrolling) Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState())) { repeat(40) { Text("Row $it", Modifier.height(48.dp)) } }
                    else Text("A sheet")
                }
            }
        }
    }

    private fun top() = rule.onNodeWithTag("sheet").getUnclippedBoundsInRoot().top.value

    @Test fun itComesUpToItsRestingPlace() {
        show()
        rule.waitForIdle()
        assertEquals(400f, top(), 1f)
        assertEquals(0, closed)
    }

    @Test fun aFastPullDownSlidesItAwayAndClosesIt() {
        show()
        rule.waitForIdle()
        rule.onNodeWithTag("sheet").performTouchInput { swipeDown(startY = 0f, endY = height.toFloat(), durationMillis = 150) }
        rule.waitForIdle()
        assertEquals(1, closed)
    }

    private fun moved() = state!!.offset

    @Test fun theSheetFollowsTheFingerWhileItIsDown() {
        show()
        rule.waitForIdle()
        assertEquals(0f, state!!.offset, 0.5f)
        rule.onNodeWithTag("sheet").performTouchInput {
            down(Offset(centerX, 20f))
            repeat(20) { moveBy(Offset(0f, 15f), delayMillis = 100) }
        }
        assertTrue(moved() >= 1f)
        assertTrue(moved() >= 100f)
        // 300 px of finger less the touch slop: well over the half a gesture node that moves with the sheet would give.
        assertTrue(moved() >= 200f)
        rule.onNodeWithTag("sheet").performTouchInput { up() }
    }

    @Test fun aSlowPullPastAThirdAlsoCloses() {
        show()
        rule.waitForIdle()
        rule.onNodeWithTag("sheet").performTouchInput {
            down(Offset(centerX, 20f))
            repeat(40) { moveBy(Offset(0f, 20f), delayMillis = 50) }
        }
        assertTrue(moved() >= 1f)
        assertTrue(moved() >= 300f)
        assertTrue(moved() >= 500f)
        assertTrue(moved() >= 700f)
        rule.onNodeWithTag("sheet").performTouchInput { up() }
        rule.waitForIdle()
        assertEquals(1, closed)
    }

    @Test fun aShortSlowPullSpringsBack() {
        show()
        rule.waitForIdle()
        rule.onNodeWithTag("sheet").performTouchInput { swipeDown(startY = 0f, endY = height * 0.15f, durationMillis = 2000) }
        rule.waitForIdle()
        assertEquals(0, closed)
        assertEquals(400f, top(), 1f)
    }

    @Test fun aTapOnTheDimmedPartSlidesItAwayAndCloses() {
        show()
        rule.waitForIdle()
        rule.onRoot().performTouchInput { click(Offset(20f, 20f)) }
        rule.waitForIdle()
        assertEquals(1, closed)
    }

    @Test fun backSlidesItAwayAndCloses() {
        show()
        rule.waitForIdle()
        rule.runOnUiThread { rule.activity.onBackPressedDispatcher.onBackPressed() }
        rule.waitForIdle()
        assertEquals(1, closed)
    }

    @Test fun aPullDownOnAListAtItsTopMovesTheSheet() {
        show(scrolling = true)
        rule.waitForIdle()
        rule.onNodeWithTag("sheet").performTouchInput { swipeDown(startY = 0f, endY = height.toFloat(), durationMillis = 150) }
        rule.waitForIdle()
        assertTrue("the list handed its pull to the sheet", closed == 1)
    }
}
