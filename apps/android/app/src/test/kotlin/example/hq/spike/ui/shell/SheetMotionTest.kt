package example.hq.spike.ui.shell

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** The rules every sheet's drag settles by: far enough or fast enough goes, anything else springs back. */
class SheetMotionTest {
    private val h = 1000f

    @Test fun aShortSlowDragSpringsBack() {
        assertFalse(SheetMotion.shouldDismiss(offset = 120f, velocity = 200f, height = h))
    }

    @Test fun pastAThirdOfTheHeightGoesEvenWhenSlow() {
        assertTrue(SheetMotion.shouldDismiss(offset = 360f, velocity = 0f, height = h))
        assertFalse(SheetMotion.shouldDismiss(offset = 340f, velocity = 0f, height = h))
    }

    @Test fun aFastFlickDownGoesFromAShortDistance() {
        assertTrue(SheetMotion.shouldDismiss(offset = 40f, velocity = 1500f, height = h))
    }

    @Test fun aFastFlickUpKeepsTheSheetEvenFarDown() {
        assertFalse(SheetMotion.shouldDismiss(offset = 700f, velocity = -1500f, height = h))
    }

    @Test fun aSheetAtRestOrNotMeasuredNeverDismissesOnRelease() {
        assertFalse(SheetMotion.shouldDismiss(offset = 0f, velocity = 5000f, height = h))
        assertFalse(SheetMotion.shouldDismiss(offset = 50f, velocity = 5000f, height = 0f))
    }

    @Test fun theSheetStaysBetweenRestAndItsOwnHeight() {
        assertEquals(0f, SheetMotion.clamp(-30f, h), 0f)
        assertEquals(500f, SheetMotion.clamp(500f, h), 0f)
        assertEquals(h, SheetMotion.clamp(1400f, h), 0f)
        assertEquals(0f, SheetMotion.clamp(50f, 0f), 0f)
    }

    @Test fun theScrimFadesWithTheSheetAndIsAbsentBeforeItIsMeasured() {
        assertEquals(1f, SheetMotion.scrimShare(0f, h), 0f)
        assertEquals(0.5f, SheetMotion.scrimShare(500f, h), 0f)
        assertEquals(0f, SheetMotion.scrimShare(h, h), 0f)
        assertEquals(0f, SheetMotion.scrimShare(0f, 0f), 0f)
    }

    @Test fun theBackGestureMovesTheSheetAQuarterOfItsHeightAtMost() {
        assertEquals(0f, SheetMotion.backOffset(0f, h), 0f)
        assertEquals(125f, SheetMotion.backOffset(0.5f, h), 0.001f)
        assertEquals(250f, SheetMotion.backOffset(1f, h), 0.001f)
        assertEquals(250f, SheetMotion.backOffset(3f, h), 0.001f)
    }

    @Test fun aTallSheetTakesNearlyAllOfAScreenHeldSideways() {
        assertEquals(152f, SheetMotion.topDp(152f, screenHeightDp = 760), 0f)
        assertEquals(24f, SheetMotion.topDp(152f, screenHeightDp = 360), 0f)
        assertEquals(8f, SheetMotion.topDp(8f, screenHeightDp = 360), 0f)
    }
}
