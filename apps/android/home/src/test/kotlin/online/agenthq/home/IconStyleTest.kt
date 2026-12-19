package online.agenthq.home

import org.junit.Assert.assertEquals
import org.junit.Test

class IconStyleTest {
    @Test fun systemAndSquircleKeepTheirStyle() {
        for (sdk in listOf(26, 33)) {
            for (hasMonochrome in listOf(false, true)) {
                assertEquals(IconStyle.System, tileFor(IconStyle.System, hasMonochrome, sdk))
                assertEquals(IconStyle.Squircle, tileFor(IconStyle.Squircle, hasMonochrome, sdk))
                assertEquals(IconStyle.Hq, tileFor(IconStyle.Hq, hasMonochrome, sdk))
            }
        }
    }

    @Test fun themedRequiresApi33AndMonochrome() {
        assertEquals(IconStyle.Squircle, tileFor(IconStyle.Themed, hasMonochrome = true, sdkInt = 26))
        assertEquals(IconStyle.Squircle, tileFor(IconStyle.Themed, hasMonochrome = false, sdkInt = 26))
        assertEquals(IconStyle.Themed, tileFor(IconStyle.Themed, hasMonochrome = true, sdkInt = 33))
        assertEquals(IconStyle.Squircle, tileFor(IconStyle.Themed, hasMonochrome = false, sdkInt = 33))
    }
}
