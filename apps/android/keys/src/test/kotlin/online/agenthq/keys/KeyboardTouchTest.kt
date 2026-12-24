package online.agenthq.keys

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class KeyboardTouchTest {
    @get:Rule val compose = createComposeRule()

    private val layout = KeyboardLayout()
    private var presses = 0
    private val typed = mutableListOf<String>()
    private val repeats = mutableListOf<Repeat>()

    private fun show() = compose.setContent {
        KeyboardView(layout, { Strip.Off }, { presses++ }, { typed.add(it.label) }, { repeats.add(it) }, {})
    }

    private fun key(description: String) = compose.onNodeWithContentDescription(description)

    @Test
    fun aTapTypesOnce() {
        show()
        key("q").performTouchInput { click() }
        key("w").performTouchInput { click() }
        compose.waitForIdle()
        assertEquals(listOf("q", "w"), typed)
        assertEquals(2, presses)
    }

    @Test
    fun aScreenReaderCanStillPressAKey() {
        show()
        key("e").performClick()
        compose.waitForIdle()
        assertEquals(listOf("e"), typed)
    }

    @Test
    fun aSecondFingerDoesNotWaitForTheFirstToLift() {
        show()
        val a = key("a").fetchSemanticsNode().boundsInRoot.center
        val b = key("s").fetchSemanticsNode().boundsInRoot.center
        compose.onRoot().performTouchInput {
            down(0, a)
            down(1, b)
        }
        compose.waitForIdle()
        assertEquals(listOf("a"), typed)
        compose.onRoot().performTouchInput {
            up(1)
            up(0)
        }
        compose.waitForIdle()
        assertEquals(listOf("a", "s"), typed)
    }

    @Test
    fun aFingerThatRollsOffItsKeyStillTypesIt() {
        show()
        key("t").performTouchInput {
            down(center)
            moveTo(bottomCenter + Offset(4f, 6f))
            up()
        }
        compose.waitForIdle()
        assertEquals(listOf("t"), typed)
    }

    @Test
    fun aFingerThatGoesSomewhereElseTypesNothing() {
        show()
        key("t").performTouchInput {
            down(center)
            moveTo(center + Offset(0f, 3f * height))
            up()
        }
        compose.waitForIdle()
        assertEquals(emptyList<String>(), typed)
    }

    @Test
    fun twoThumbsOnOneKeyTypeItTwice() {
        show()
        val l = key("l").fetchSemanticsNode().boundsInRoot
        compose.onRoot().performTouchInput {
            down(0, l.center)
            down(1, l.center + Offset(8f, 8f))
            up(0)
            up(1)
        }
        compose.waitForIdle()
        assertEquals(listOf("l", "l"), typed)
    }

    @Test
    fun theVeryEdgeOfTheScreenAndTheGapsBetweenKeysType() {
        show()
        val q = key("q").fetchSemanticsNode().boundsInRoot
        val w = key("w").fetchSemanticsNode().boundsInRoot
        compose.onRoot().performTouchInput {
            click(Offset(q.left - 1f, q.center.y))
            click(Offset((q.right + w.left) / 2, q.bottom + 1f))
        }
        compose.waitForIdle()
        assertEquals(2, typed.size)
        assertEquals("q", typed[0])
    }

    @Test
    fun heldBackspaceDeletesOnTouchThenRepeatsUntilLifted() {
        show()
        compose.mainClock.autoAdvance = false
        key("Backspace").performTouchInput { down(center) }
        compose.mainClock.advanceTimeByFrame()
        assertEquals(listOf("⌫"), typed)
        assertTrue(repeats.isEmpty())
        compose.mainClock.advanceTimeBy(700)
        assertTrue("repeats: ${repeats.size}", repeats.size >= 3)
        key("Backspace").performTouchInput { up() }
        compose.mainClock.advanceTimeByFrame()
        val done = repeats.size
        compose.mainClock.advanceTimeBy(500)
        assertEquals(done, repeats.size)
        assertEquals(listOf("⌫"), typed)
    }
}
