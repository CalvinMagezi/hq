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

    @Test fun aReportWaitsForItsGapAndSoonerWhenTheHubAsked() {
        assertEquals("the first one", 0L, DeviceFactsRules.waitMs(0, 100, asked = false, changed = false))
        assertEquals(299_000L, DeviceFactsRules.waitMs(1_000, 2_000, asked = false, changed = false))
        assertEquals("a change", 11_000L, DeviceFactsRules.waitMs(1_000, 20_000, asked = false, changed = true))
        assertEquals(0L, DeviceFactsRules.waitMs(1_000, 31_000, asked = false, changed = true))
        assertEquals("an ask keeps a short gap and is not dropped", 3_000L, DeviceFactsRules.waitMs(1_000, 3_000, asked = true, changed = false))
        assertEquals(0L, DeviceFactsRules.waitMs(1_000, 7_000, asked = true, changed = false))
        assertEquals("the clock was set back", 0L, DeviceFactsRules.waitMs(9_000, 2_000, asked = false, changed = false))
    }

    @Test fun dataUseCountsEachSliceInThePeriodsItsMiddleFallsIn() {
        fun slice(start: Long, bytes: Long) = DeviceFactsRules.Bucket(start, start + 10, bytes)
        // A month that began after the week did, as in the first days of a month.
        val mobile = listOf(slice(0, 1), slice(96, 2), slice(200, 4))
        val used = DeviceFactsRules.dataUse(7, mobile, listOf(slice(200, 8)), dayStartMs = 150, weekStartMs = 0, monthStartMs = 100)
        assertEquals(DeviceFactsRules.Traffic(4, 8), used.today)
        assertEquals(DeviceFactsRules.Traffic(7, 8), used.week)
        assertEquals(DeviceFactsRules.Traffic(6, 8), used.month)
    }

    @Test fun updateDownloadsAreCountedApart() {
        fun slice(start: Long, bytes: Long) = DeviceFactsRules.Bucket(start, start + 10, bytes)
        val use = DeviceFactsRules.dataUse(
            7, listOf(slice(200, 90)), emptyList(), dayStartMs = 150, weekStartMs = 0, monthStartMs = 0,
            updates = listOf(slice(200, 60)) to emptyList(),
        )
        assertEquals(DeviceFactsRules.Traffic(60, 0), use.updates?.today)
        assertEquals(DeviceFactsRules.Traffic(90, 0), use.today)
        val out = DeviceFactsRules.report(DeviceFactsRules.Reading(1, null, null, null, null, use))
        assertTrue(out, out.contains(""""updates":{"today":{"mobile_bytes":60,"wifi_bytes":0}"""))
    }

    @Test fun dataUseIsReportedWithItsOwnTime() {
        val none = DeviceFactsRules.Traffic(0, 0)
        val use = DeviceFactsRules.DataUse(5, DeviceFactsRules.Traffic(3, 4), none, none)
        val out = DeviceFactsRules.report(DeviceFactsRules.Reading(7, null, null, null, null, use))
        assertTrue(out, out.contains(""""data_use":{"today":{"mobile_bytes":3,"wifi_bytes":4},"last_7_days":{"mobile_bytes":0,"wifi_bytes":0}"""))
        assertTrue(out, out.contains(""""parts_at":{"data_use":5}"""))
    }
}
