package example.hq.spike.bridge

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class PowerWatcherTest {
    @Test fun aLevelBecomesAPercentAndNoLevelBecomesUnknown() {
        assertEquals(42, PowerWatcher.percent(84, 200))
        assertEquals(100, PowerWatcher.percent(300, 100))
        assertNull(PowerWatcher.percent(-1, 100))
        assertNull(PowerWatcher.percent(50, 0))
    }

    @Test fun aChargerIsOnlySaidWhenTheSystemSaid() {
        assertEquals(true, PowerWatcher.charging(status = 3, plugged = 2))
        assertEquals(false, PowerWatcher.charging(status = 3, plugged = 0))
        assertNull(PowerWatcher.charging(status = 1, plugged = 0))
        assertNull(PowerWatcher.charging(status = -1, plugged = 0))
    }

    @Test fun theFileHoldsOnlyTheReadingAndTheTime() {
        assertEquals("""{"battery_percent":15,"on_charger":false,"at":7}""", PowerWatcher.report(15, false, 7))
        assertEquals("""{"battery_percent":null,"on_charger":null,"at":7}""", PowerWatcher.report(null, null, 7))
    }
}
