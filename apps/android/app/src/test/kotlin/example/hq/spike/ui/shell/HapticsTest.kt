package example.hq.spike.ui.shell

import android.view.HapticFeedbackConstants
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class HapticsTest {
    @Test fun aTickNeedsTouchFeedbackOnAndAnimationsOn() {
        assertTrue(Haptics.enabled(true, 1f))
        assertFalse(Haptics.enabled(false, 1f))
        assertFalse("Remove animations also means no extras", Haptics.enabled(true, 0f))
    }

    @Test fun aConfirmIsTheFirmTickFromAndroid11AndALightOneBefore() {
        assertEquals(HapticFeedbackConstants.CLOCK_TICK, Haptics.constant(Haptic.Confirm, 29))
        assertEquals(16, Haptics.constant(Haptic.Confirm, 30))
        assertEquals(HapticFeedbackConstants.CLOCK_TICK, Haptics.constant(Haptic.Tick, 35))
    }
}
