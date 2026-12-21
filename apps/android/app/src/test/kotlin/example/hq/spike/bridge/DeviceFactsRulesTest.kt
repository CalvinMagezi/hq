package example.hq.spike.bridge

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class DeviceFactsRulesTest {
    @Test fun healthAndChargeSourceAreWordsFromAClosedListAndAnythingElseIsLeftOut() {
        assertEquals("good", DeviceFactsRules.health(2))
        assertEquals("overheat", DeviceFactsRules.health(3))
        assertEquals("failure", DeviceFactsRules.health(6))
        assertNull(DeviceFactsRules.health(1))
        assertNull(DeviceFactsRules.health(99))
        assertEquals("ac", DeviceFactsRules.chargeType(1))
        assertEquals("usb", DeviceFactsRules.chargeType(2))
        assertEquals("wireless", DeviceFactsRules.chargeType(4))
        assertNull(DeviceFactsRules.chargeType(0))
    }

    @Test fun temperatureIsTenthsOfADegreeAndAnImpossibleOneIsLeftOut() {
        assertEquals(31.5, DeviceFactsRules.tempCelsius(315)!!, 0.0)
        assertNull(DeviceFactsRules.tempCelsius(Int.MIN_VALUE))
        assertNull(DeviceFactsRules.tempCelsius(9000))
    }

    @Test fun networkKindAndMeteringOnlyWhenTheSystemSaid() {
        assertEquals(DeviceFactsRules.Net("wifi", false), DeviceFactsRules.network(true, false, false, true))
        assertEquals(DeviceFactsRules.Net("cellular", true), DeviceFactsRules.network(false, true, false, false))
        assertEquals(DeviceFactsRules.Net("unknown", null), DeviceFactsRules.network(false, false, false, null))
    }

    @Test fun memoryIsAPercentOfAllAndNoTotalIsUnknown() {
        assertEquals(22.5, DeviceFactsRules.memoryFreePercent(450, 2000)!!, 0.0)
        assertNull(DeviceFactsRules.memoryFreePercent(10, 0))
        assertNull(DeviceFactsRules.memoryFreePercent(3000, 2000))
    }

    @Test fun throttlingStartsAtModerate() {
        assertEquals(false, DeviceFactsRules.throttled(1))
        assertEquals(true, DeviceFactsRules.throttled(2))
        assertNull(DeviceFactsRules.throttled(-1))
    }

    @Test fun theReportHoldsOnlyWhatWasReadAndTimesEachPart() {
        val full = DeviceFactsRules.report(
            DeviceFactsRules.Reading(
                7,
                DeviceFactsRules.Power(81, false, "good", "none".takeIf { false }, 31.5, false),
                false,
                DeviceFactsRules.Net("wifi", false),
                22.5,
            ),
        )
        assertEquals(
            """{"schema":1,"platform":"android","taken_at":7,"power":{"battery_percent":81,"on_charger":false,"health":"good","saver":false},""" +
                """"thermal":{"celsius":31.5,"throttled":false},"memory":{"free_percent":22.5},"network":{"kind":"wifi","metered":false},""" +
                """"parts_at":{"power":7,"thermal":7,"memory":7,"network":7}}""",
            full,
        )
        // Nothing read: the report still says when, and carries no part.
        val none = DeviceFactsRules.report(DeviceFactsRules.Reading(9, null, null, null, null))
        assertEquals("""{"schema":1,"platform":"android","taken_at":9,"parts_at":{}}""", none)
    }

    @Test fun aWriteWaitsThirtySecondsUnlessTheHubAsked() {
        assertTrue(DeviceFactsRules.mayWrite(0, 100, false))
        assertFalse(DeviceFactsRules.mayWrite(1_000, 20_000, false))
        assertTrue(DeviceFactsRules.mayWrite(1_000, 31_000, false))
        assertTrue(DeviceFactsRules.mayWrite(1_000, 7_000, true))
        assertFalse(DeviceFactsRules.mayWrite(1_000, 3_000, true))
    }
}
