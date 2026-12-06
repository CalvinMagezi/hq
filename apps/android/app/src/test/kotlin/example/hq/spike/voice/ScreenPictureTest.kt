package example.hq.spike.voice

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ScreenPictureTest {
    private val own = "online.agenthq.app"

    @Test fun aPhoneScreenIsShrunkToTheLongerSideAndKeepsItsShape() {
        assertEquals(720 to 1_600, ScreenPictureRules.size(1_080, 2_400))
        assertEquals(1_600 to 720, ScreenPictureRules.size(2_400, 1_080))
    }

    @Test fun aSmallPictureIsNeverMadeLarger() {
        assertEquals(480 to 800, ScreenPictureRules.size(480, 800))
        assertEquals(1_600 to 900, ScreenPictureRules.size(1_600, 900))
    }

    @Test fun anOddSizeNeverCollapsesToNothing() {
        assertEquals(1 to 1_600, ScreenPictureRules.size(1, 20_000))
        assertEquals(0 to 0, ScreenPictureRules.size(0, 0))
    }

    @Test fun anyAppIsPicturedExceptTheOnesTheAddressAndTextRulesAlsoKeepOut() {
        assertTrue(ScreenPictureRules.allowed("com.google.android.youtube", own))
        assertTrue(ScreenPictureRules.allowed("com.whatsapp", own))
        assertFalse(ScreenPictureRules.allowed("com.mtn.momo", own))
        assertFalse(ScreenPictureRules.allowed("com.stanbic.bank", own))
        assertFalse(ScreenPictureRules.allowed("com.x8bit.bitwarden", own))
        assertFalse(ScreenPictureRules.allowed("com.android.systemui", own))
        assertFalse(ScreenPictureRules.allowed(own, own))
    }

    @Test fun anAppThatDidNotSayWhichItIsIsNotPictured() {
        assertFalse(ScreenPictureRules.allowed(null, own))
        assertFalse(ScreenPictureRules.allowed("  ", own))
    }
}
