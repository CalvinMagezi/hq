package online.agenthq.home

import org.junit.Assert.assertEquals
import org.junit.Test

class HomeAllAppsTest {
    @Test fun theRailPointsAtTheFirstAppUnderEachLetter() {
        val names = listOf("1password", "airtel", "amazon", "bank", "calendar", "camera")
        assertEquals(
            listOf(AppSection("#", 0), AppSection("A", 1), AppSection("B", 3), AppSection("C", 4)),
            appSections(names),
        )
    }

    @Test fun aTouchPicksTheLetterUnderItAndStaysOnTheRail() {
        assertEquals(0, railSlot(-20f, 100, 4))
        assertEquals(1, railSlot(30f, 100, 4))
        assertEquals(3, railSlot(100f, 100, 4))
        assertEquals(3, railSlot(500f, 100, 4))
        assertEquals(0, railSlot(10f, 0, 4))
    }
}
