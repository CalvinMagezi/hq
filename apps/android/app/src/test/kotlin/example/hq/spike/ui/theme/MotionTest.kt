package example.hq.spike.ui.theme

import org.junit.Assert.assertTrue
import org.junit.Test

class MotionTest {
    @Test fun aPressedButtonStaysReadable() {
        assertTrue(Motion.PRESSED_SCALE in 0.9f..0.99f)
        assertTrue(Motion.PRESSED_ALPHA >= 0.8f)
    }

    @Test fun theTimesAreShortAndInOrder() {
        assertTrue(Motion.FAST_MS < Motion.STANDARD_MS && Motion.STANDARD_MS < Motion.SLOW_MS)
        assertTrue(Motion.SLOW_MS <= 300)
    }
}
