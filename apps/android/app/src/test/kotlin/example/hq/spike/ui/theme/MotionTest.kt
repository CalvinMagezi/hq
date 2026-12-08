package example.hq.spike.ui.theme

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class MotionTest {
    private val fling = 600f * 3f // 600 dp per second on a 3x screen

    @Test fun aFullTripTakesTheSlowTimeAndAShortOneNeverLessThanTheFastTime() {
        assertEquals(Motion.SLOW_MS, Motion.travelMs(0f, 1f))
        assertEquals(Motion.SLOW_MS, Motion.travelMs(1f, 0f))
        assertEquals(Motion.FAST_MS, Motion.travelMs(0.9f, 1f))
        assertEquals(Motion.FAST_MS, Motion.travelMs(0.5f, 0.5f))
        assertEquals(150, Motion.travelMs(1f, 0.5f))
    }

    @Test fun theFingerMovesTheSheetButNeverPastOpenOrGone() {
        assertEquals(0.75f, SheetDrag.after(1f, 100f, 400f), 0.0001f)
        assertEquals(0f, SheetDrag.after(0.1f, 900f, 400f), 0.0001f)
        assertEquals(1f, SheetDrag.after(0.9f, -900f, 400f), 0.0001f)
        assertEquals(0.5f, SheetDrag.after(0.5f, 40f, 0f), 0.0001f)
    }

    @Test fun aFastDownwardFlingClosesEvenWhenLittleMoved() {
        assertTrue(SheetDrag.closes(0.95f, fling + 1f, fling))
    }

    @Test fun aFastUpwardFlingKeepsItOpenEvenWhenMostWentDown() {
        assertFalse(SheetDrag.closes(0.2f, -fling - 1f, fling))
    }

    @Test fun aSlowReleaseDecidesByHowMuchIsLeft() {
        assertTrue(SheetDrag.closes(0.5f, 0f, fling))
        assertFalse(SheetDrag.closes(0.8f, 0f, fling))
        assertFalse(SheetDrag.closes(0.65f, 0f, fling))
    }

    @Test fun aSheetThatIsAllTheWayUpNeverCloses() {
        assertFalse(SheetDrag.closes(1f, 99_999f, fling))
    }

    @Test fun pushingUpTakesTheSheetBackBeforeTheListScrolls() {
        // 300 px of the 1000 px sheet is down: an upward push of 200 px is all taken, 500 px only the 300 px that are down.
        assertEquals(-200f, SheetDrag.takesBack(0.7f, -200f, 1000f), 0.0001f)
        assertEquals(-300f, SheetDrag.takesBack(0.7f, -500f, 1000f), 0.0001f)
    }

    @Test fun pullingDownOrAnOpenSheetTakesNothingBack() {
        assertEquals(0f, SheetDrag.takesBack(0.7f, 50f, 1000f), 0f)
        assertEquals(0f, SheetDrag.takesBack(1f, -50f, 1000f), 0f)
        assertEquals(0f, SheetDrag.takesBack(0.5f, -50f, 0f), 0f)
    }

    @Test fun aPressedButtonStaysReadable() {
        assertTrue(Motion.PRESSED_SCALE in 0.9f..0.99f)
        assertTrue(Motion.PRESSED_ALPHA >= 0.8f)
    }
}
