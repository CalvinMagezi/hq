package online.agenthq.keys

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTouchInput
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** Holding a letter for its mark, and sliding along the space bar to move the cursor. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class SlideAndHoldTest {
    @get:Rule val compose = createComposeRule()

    private val typed = mutableListOf<String>()
    private val steps = mutableListOf<Int>()

    private fun show(slides: Boolean = true) = compose.setContent {
        val cursor = if (slides) CursorSlide({ steps.add(it) }) else CursorSlide.None
        KeyboardView(KeyboardLayout(), { Strip.Off }, {}, { typed.add(it.label) }, {}, {}, cursor = cursor)
    }

    private fun key(description: String) = compose.onNodeWithContentDescription(description)

    private fun hold(description: String, millis: Long) {
        compose.mainClock.autoAdvance = false
        key(description).performTouchInput { down(center) }
        compose.mainClock.advanceTimeBy(millis)
        key(description).performTouchInput { up() }
        compose.mainClock.advanceTimeByFrame()
    }

    private fun slide(from: String, keyWidths: Float) {
        val start = key(from).fetchSemanticsNode().boundsInRoot.center
        val width = key("q").fetchSemanticsNode().boundsInRoot.width
        compose.onRoot().performTouchInput {
            down(start)
            // In small steps, as a finger goes.
            for (i in 1..20) moveTo(start + Offset(width * keyWidths * i / 20, 0f))
            up()
        }
        compose.waitForIdle()
    }

    @Test
    fun aHeldLetterTypesItsMarkAndNotTheLetter() {
        show()
        hold("q", 500)
        assertEquals(listOf("%"), typed)
    }

    @Test
    fun aLetterLiftedSoonIsStillTheLetter() {
        show()
        hold("q", 200)
        assertEquals(listOf("q"), typed)
    }

    @Test
    fun aLetterFollowedByAnotherIsNotTurnedIntoItsMark() {
        show()
        compose.mainClock.autoAdvance = false
        val a = key("a").fetchSemanticsNode().boundsInRoot.center
        val s = key("s").fetchSemanticsNode().boundsInRoot.center
        compose.onRoot().performTouchInput {
            down(0, a)
            down(1, s)
            up(1)
        }
        compose.mainClock.advanceTimeBy(600)
        compose.onRoot().performTouchInput { up(0) }
        compose.mainClock.advanceTimeByFrame()
        assertEquals(listOf("a", "s"), typed)
    }

    @Test
    fun aScreenReaderCanTypeTheMark() {
        show()
        key("m").performSemanticsAction(SemanticsActions.OnLongClick)
        compose.waitForIdle()
        assertEquals(listOf("?"), typed)
    }

    @Test
    fun slidingTheSpaceBarMovesTheCursorAndTypesNoSpace() {
        show()
        slide("Space", -2f)
        assertEquals(emptyList<String>(), typed)
        assertTrue("steps: $steps", steps.size >= 3 && steps.all { it == -1 })
    }

    @Test
    fun aSlideCanTurnBack() {
        show()
        val start = key("Space").fetchSemanticsNode().boundsInRoot.center
        val width = key("q").fetchSemanticsNode().boundsInRoot.width
        compose.onRoot().performTouchInput {
            down(start)
            moveTo(start + Offset(width * 2, 0f))
            moveTo(start)
            up()
        }
        compose.waitForIdle()
        assertTrue("steps: $steps", 1 in steps && -1 in steps)
        assertEquals(emptyList<String>(), typed)
    }

    @Test
    fun aSpaceThatDriftsALittleIsStillASpace() {
        show()
        slide("Space", 0.5f)
        assertEquals(listOf(" "), typed)
        assertTrue(steps.isEmpty())
    }

    @Test
    fun whereTheCursorCannotBeMovedASlideIsASpace() {
        show(slides = false)
        slide("Space", 1.5f)
        assertEquals(listOf(" "), typed)
        assertTrue(steps.isEmpty())
    }
}
