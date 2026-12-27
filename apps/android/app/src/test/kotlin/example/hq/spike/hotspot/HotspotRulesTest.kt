package example.hq.spike.hotspot

import example.hq.spike.hotspot.HotspotRules.Act
import example.hq.spike.hotspot.HotspotRules.Block
import example.hq.spike.hotspot.HotspotRules.Memory
import example.hq.spike.hotspot.HotspotRules.Why
import example.hq.spike.hotspot.HotspotRules.Wifi
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class HotspotRulesTest {
    private val minute = 60_000L
    private val gb = 1024L * 1024 * 1024

    /** A phone, its hotspot and the rules, stepped through time. */
    private inner class Phone(var memory: Memory = Memory(atHome = true)) {
        var now = 1_000_000L
        var wifi = Wifi.Online
        var hotspot = false
        var radio = true
        var battery = 80
        var charging = false
        var bytes: Long? = 0
        var enabled = true
        val acts = mutableListOf<Act>()

        fun look(after: Long = 0): HotspotRules.Step {
            now += after
            val step = HotspotRules.step(memory, HotspotRules.Sight(now, wifi, hotspot, radio, battery, charging, bytes), enabled)
            memory = step.memory
            when (step.act) {
                Act.Start -> hotspot = true
                is Act.Stop -> hotspot = false
                Act.Nothing -> Unit
            }
            if (step.act != Act.Nothing) acts += step.act
            return step
        }

        /** Home Wi-Fi goes and stays gone until the hotspot is on. */
        fun cut() {
            wifi = Wifi.None
            look()
            look(HotspotRules.GRACE_MS)
            assertTrue("the hotspot came on", hotspot)
        }
    }

    @Test
    fun aCutTurnsTheHotspotOnOnlyAfterTheGraceTime() {
        val phone = Phone()
        phone.wifi = Wifi.None
        assertEquals(phone.now + HotspotRules.GRACE_MS, phone.look().nextAt)
        phone.look(HotspotRules.GRACE_MS - 1)
        assertTrue(phone.acts.isEmpty())
        phone.look(1)
        assertEquals(listOf<Act>(Act.Start), phone.acts)
    }

    @Test
    fun aRouterRestartingTurnsNothingOn() {
        val phone = Phone()
        phone.wifi = Wifi.None
        phone.look()
        phone.wifi = Wifi.Online
        phone.look(2 * minute)
        phone.wifi = Wifi.None
        phone.look(minute)
        phone.look(2 * minute)
        assertTrue("the grace time starts again", phone.acts.isEmpty())
    }

    @Test
    fun workingWifiTurnsItOffOnceItHasStayed() {
        val phone = Phone()
        phone.cut()
        phone.wifi = Wifi.Online
        phone.look(minute)
        assertTrue("not on the first sight of it", phone.hotspot)
        phone.look(HotspotRules.SETTLE_MS)
        assertEquals(Act.Stop(Why.WifiBack), phone.acts.last())
        assertEquals(false, phone.memory.ours)
        assertNull(phone.memory.startBytes)
    }

    @Test
    fun aRouterWithNoInternetYetKeepsTheHotspotOn() {
        val phone = Phone()
        phone.cut()
        phone.wifi = Wifi.Joined
        phone.look(10 * minute)
        assertTrue(phone.hotspot)
    }

    @Test
    fun awayFromHomeNothingHappens() {
        val phone = Phone(Memory(atHome = false))
        phone.wifi = Wifi.None
        phone.look()
        phone.look(60 * minute)
        assertTrue(phone.acts.isEmpty())
    }

    @Test
    fun theOwnersOwnHotspotIsLeftAlone() {
        val phone = Phone()
        phone.hotspot = true
        phone.wifi = Wifi.None
        phone.look()
        phone.battery = 5
        phone.look(60 * minute)
        phone.wifi = Wifi.Online
        phone.look(minute)
        phone.look(5 * minute)
        phone.enabled = false
        phone.look()
        assertTrue(phone.acts.isEmpty())
        assertTrue(phone.hotspot)
    }

    @Test
    fun aPhoneThatCannotSeeWifiDropsTheHotspotToLookAndBringsItBack() {
        val phone = Phone()
        phone.cut()
        phone.radio = false
        phone.look(HotspotRules.LOOK_EVERY_MS)
        assertEquals(Act.Stop(Why.Look), phone.acts.last())
        phone.radio = true
        phone.look(HotspotRules.LOOK_MS - 1)
        assertEquals("still looking", false, phone.hotspot)
        phone.look(1)
        assertEquals(Act.Start, phone.acts.last())
    }

    @Test
    fun aLookThatFindsTheRouterLeavesTheHotspotOff() {
        val phone = Phone()
        phone.cut()
        phone.radio = false
        phone.look(HotspotRules.LOOK_EVERY_MS)
        phone.radio = true
        phone.wifi = Wifi.Online
        phone.look(10_000)
        phone.look(HotspotRules.SETTLE_MS)
        assertEquals(false, phone.hotspot)
        assertEquals(false, phone.memory.ours)
    }

    @Test
    fun aRouterThatFlapsAfterALookIsNotWaitedOnForAQuarterHour() {
        val phone = Phone()
        phone.cut()
        phone.radio = false
        phone.look(HotspotRules.LOOK_EVERY_MS)
        phone.wifi = Wifi.Online
        phone.look(10_000)
        phone.wifi = Wifi.None
        phone.look(10_000)
        phone.look(HotspotRules.GRACE_MS)
        assertTrue(phone.hotspot)
    }

    @Test
    fun theDataLimitEndsItUntilWifiIsBack() {
        val phone = Phone()
        phone.cut()
        phone.bytes = 3 * gb
        phone.look(HotspotRules.CHECK_MS)
        assertEquals(Act.Stop(Why.DataLimit), phone.acts.last())
        phone.look(60 * minute)
        assertEquals(false, phone.hotspot)
        phone.wifi = Wifi.Online
        phone.look()
        phone.look(HotspotRules.SETTLE_MS)
        assertNull(phone.memory.blocked)
        phone.cut()
    }

    @Test
    fun aLowBatteryEndsItAndAChargerBringsItBack() {
        val phone = Phone()
        phone.cut()
        phone.battery = 15
        phone.look(HotspotRules.CHECK_MS)
        assertEquals(Act.Stop(Why.Battery), phone.acts.last())
        phone.charging = true
        phone.look(minute)
        assertEquals(Act.Start, phone.acts.last())
    }

    @Test
    fun turnedOffBySomethingElseItWaitsBeforeTryingAgain() {
        val phone = Phone()
        phone.cut()
        phone.hotspot = false
        phone.look(minute)
        assertEquals(false, phone.memory.ours)
        phone.look(HotspotRules.RETRY_MS - 1)
        assertEquals(false, phone.hotspot)
        phone.look(1)
        assertTrue(phone.hotspot)
    }

    @Test
    fun theOwnersTurnOffHoldsUntilWifiIsBack() {
        val phone = Phone()
        phone.cut()
        phone.memory = HotspotRules.ownerStopped(phone.memory)
        phone.hotspot = false
        phone.look(60 * minute)
        assertEquals(false, phone.hotspot)
        assertEquals(Block.Owner, phone.memory.blocked)
    }

    @Test
    fun aRefusedStartIsNotRepeatedAtOnce() {
        val phone = Phone()
        phone.cut()
        phone.hotspot = false
        phone.memory = HotspotRules.startFailed(phone.memory, phone.now)
        assertEquals(phone.now + HotspotRules.RETRY_MS, phone.look().nextAt)
        assertEquals(1, phone.acts.size)
    }

    @Test
    fun switchingTheFeatureOffTakesDownOnlyItsOwnHotspot() {
        val phone = Phone()
        phone.cut()
        phone.enabled = false
        phone.look()
        assertEquals(Act.Stop(Why.SwitchedOff), phone.acts.last())
    }

    @Test
    fun aRestartedPhoneCountsDataAfresh() {
        val phone = Phone()
        phone.bytes = 5 * gb
        phone.cut()
        phone.hotspot = false
        phone.bytes = 1
        phone.look(minute)
        phone.look(HotspotRules.RETRY_MS)
        assertEquals(1L, phone.memory.startBytes)
    }

    @Test
    fun theSameRouterGivesTheSameMarkAndAnotherDoesNot() {
        val home = PowerCutHotspot.markOf("192.0.2.1", listOf("192.0.2.53", "192.0.2.54"))
        assertEquals(home, PowerCutHotspot.markOf("192.0.2.1", listOf("192.0.2.54", "192.0.2.53")))
        assertTrue(home != PowerCutHotspot.markOf("198.51.100.1", listOf("192.0.2.53")))
        assertNull(PowerCutHotspot.markOf(null, listOf("192.0.2.53")))
    }

    private fun Phone.ask(): HotspotRules.Step {
        val step = HotspotRules.asked(memory, HotspotRules.Sight(now, wifi, hotspot, radio, battery, charging, bytes), enabled)
        memory = step.memory
        if (step.act == Act.Start) hotspot = true
        if (step.act != Act.Nothing) acts += step.act
        return step
    }

    @Test
    fun askedForWithWifiUpItStaysForTheHoldAndThenGoes() {
        val phone = Phone()
        phone.look()
        phone.ask()
        assertTrue(phone.hotspot)
        phone.look(HotspotRules.SETTLE_MS * 3)
        phone.look(HotspotRules.HOLD_MS - HotspotRules.SETTLE_MS * 4)
        assertTrue("held", phone.hotspot)
        phone.look(HotspotRules.SETTLE_MS * 2)
        assertEquals(listOf(Act.Start, Act.Stop(Why.WifiBack)), phone.acts)
    }

    @Test
    fun askedForDuringACutItStillGoesWhenWifiReturns() {
        val phone = Phone()
        phone.wifi = Wifi.None
        phone.look()
        phone.ask()
        assertTrue("no waiting for the grace time", phone.hotspot)
        phone.wifi = Wifi.Online
        phone.look(minute)
        phone.look(HotspotRules.SETTLE_MS)
        assertEquals(listOf(Act.Start, Act.Stop(Why.WifiBack)), phone.acts)
    }

    @Test
    fun aHeldHotspotIsNotDroppedToLookForWifi() {
        val phone = Phone()
        phone.look()
        phone.ask()
        phone.wifi = Wifi.None
        phone.radio = false
        phone.look(minute)
        phone.look(HotspotRules.LOOK_EVERY_MS * 2)
        assertTrue(phone.hotspot)
        phone.look(HotspotRules.HOLD_MS)
        assertEquals(Act.Stop(Why.Look), phone.acts.last())
    }

    @Test
    fun anAskBeatsAnEarlierTurnOffAndASpentDataLimit() {
        val phone = Phone()
        phone.cut()
        phone.memory = HotspotRules.ownerStopped(phone.memory)
        phone.hotspot = false
        phone.ask()
        assertTrue(phone.hotspot)
        phone.bytes = 4 * gb
        phone.look(minute)
        assertEquals(Act.Stop(Why.DataLimit), phone.acts.last())
        phone.ask()
        phone.look(minute)
        assertTrue("a fresh allowance", phone.hotspot)
    }

    @Test
    fun aHeldHotspotStillStopsAtTheLimits() {
        val phone = Phone()
        phone.look()
        phone.ask()
        phone.battery = HotspotRules.BATTERY_FLOOR
        phone.look(minute)
        assertEquals(Act.Stop(Why.Battery), phone.acts.last())
        phone.ask()
        assertTrue("a flat phone starts nothing", !phone.hotspot)
    }

    @Test
    fun withTheAutomaticSwitchOffAnAskedHotspotIsLeftAlone() {
        val phone = Phone()
        phone.enabled = false
        phone.ask()
        assertTrue(phone.hotspot)
        phone.look(HotspotRules.HOLD_MS * 2)
        assertEquals(listOf<Act>(Act.Start), phone.acts)
    }

    @Test
    fun anAskLeavesTheOwnersOwnHotspotTheirs() {
        val phone = Phone()
        phone.hotspot = true
        phone.ask()
        assertNull(phone.memory.heldUntil)
        assertTrue(!phone.memory.ours && phone.acts.isEmpty())
    }
}
