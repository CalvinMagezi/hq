package example.hq.spike.ui.notes

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** When the foot of a note page steps aside: down the note hides it, a short pull back up brings it back, a wobble does neither. */
class ReadingChromeTest {
    @Test fun itStartsOnScreen() = assertTrue(ReadingChrome().shown)

    @Test fun readingDownHidesItOncePastTheThreshold() {
        val c = ReadingChrome(48f)
        c.onMoved(-20f)
        assertTrue(c.shown)
        c.onMoved(-30f)
        assertFalse(c.shown)
    }

    @Test fun aPullBackUpBringsItBack() {
        val c = ReadingChrome(48f)
        c.onMoved(-200f)
        assertFalse(c.shown)
        c.onMoved(30f)
        assertFalse(c.shown)
        c.onMoved(30f)
        assertTrue(c.shown)
    }

    @Test fun aWobbleOfTheThumbChangesNothing() {
        val c = ReadingChrome(48f)
        repeat(20) { c.onMoved(-10f); c.onMoved(10f) }
        assertTrue(c.shown)
        c.onMoved(-200f)
        repeat(20) { c.onMoved(10f); c.onMoved(-10f) }
        assertFalse(c.shown)
    }

    @Test fun showPutsItBackAndForgetsTheRun() {
        val c = ReadingChrome(48f)
        c.onMoved(-100f)
        c.show()
        assertTrue(c.shown)
        c.onMoved(-30f)
        assertTrue(c.shown)
    }

    @Test fun noMovementIsNotAMovement() {
        val c = ReadingChrome(48f)
        c.onMoved(-100f)
        c.onMoved(0f)
        assertFalse(c.shown)
    }
}
