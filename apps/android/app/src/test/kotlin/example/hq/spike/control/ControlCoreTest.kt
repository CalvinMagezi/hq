package example.hq.spike.control

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ControlCoreTest {
    private val t0 = 1_000_000L
    private val off = ControlState()

    @Test fun everythingIsOffUntilTheOwnerTurnsItOn() {
        Rung.entries.forEach { assertFalse(ControlCore.allows(off, it, t0)) }
    }

    @Test fun aRungOnlyAllowsItsOwnSwitch() {
        val s = ControlCore.enable(off, Rung.Switches, Who.Owner, t0)
        assertTrue(ControlCore.allows(s, Rung.Switches, t0))
        assertFalse(ControlCore.allows(s, Rung.Shell, t0))
        assertNull(s.on.getValue(Rung.Switches).expiresAtMs)
    }

    @Test fun theShellRungEndsAfterFifteenMinutesAndScreenControlAfterTwelveHours() {
        val s = ControlCore.enable(ControlCore.enable(off, Rung.Shell, Who.Mac, t0), Rung.Operator, Who.Owner, t0)
        val shell = t0 + 15 * 60_000L
        val screen = t0 + 12 * 60 * 60_000L
        assertEquals(shell, s.on.getValue(Rung.Shell).expiresAtMs)
        assertEquals(screen, s.on.getValue(Rung.Operator).expiresAtMs)
        assertTrue(ControlCore.allows(s, Rung.Shell, shell - 1))
        assertFalse(ControlCore.allows(s, Rung.Shell, shell))
        assertEquals(shell, s.expiresAtMs)
        assertEquals(setOf(Rung.Operator), ControlCore.sweep(s, shell).on.keys)
        assertTrue(ControlCore.allows(s, Rung.Operator, screen - 1))
        assertTrue(ControlCore.sweep(s, screen).on.isEmpty())
    }

    @Test fun theSweepEndsTheActionsRunningUnderARungThatRanOut() {
        var s = ControlCore.enable(off, Rung.Shell, Who.Mac, t0)
        s = ControlCore.begin(s, Rung.Shell, "adb.grant.1", t0)!!
        assertTrue(s.isActing)
        val swept = ControlCore.sweep(s, t0 + AUTO_OFF_MS)
        assertFalse(swept.isActing)
    }

    @Test fun theScreenGoingOffEndsTheShellRungAndLeavesScreenControlForUseWhileAway() {
        var s = ControlCore.enable(off, Rung.Switches, Who.Owner, t0)
        s = ControlCore.enable(s, Rung.Shell, Who.Mac, t0)
        s = ControlCore.enable(s, Rung.Operator, Who.Owner, t0)
        assertEquals(setOf(Rung.Switches, Rung.Operator), ControlCore.screenOff(s).on.keys)
        assertTrue(ControlCore.stop(s).on.isEmpty())
    }

    @Test fun anActionNeedsItsRungOnAndAMachineName() {
        val on = ControlCore.enable(off, Rung.Switches, Who.Owner, t0)
        assertNull(ControlCore.begin(off, Rung.Switches, "mode.set.1", t0))
        assertNull(ControlCore.begin(on, Rung.Switches, "Read my notifications", t0))
        assertNull(ControlCore.begin(on, Rung.Switches, "", t0))
        assertNull(ControlCore.begin(on, Rung.Shell, "mode.set.1", t0))
        val started = ControlCore.begin(on, Rung.Switches, "mode.set.1", t0)
        assertNotNull(started)
        assertEquals(Rung.Switches, started!!.actingRung)
        assertFalse(ControlCore.end(started, "mode.set.1").isActing)
    }

    @Test fun stopEndsEveryActionAndTurnsEveryRungOff() {
        var s = ControlCore.enable(off, Rung.Switches, Who.Owner, t0)
        s = ControlCore.enable(s, Rung.Shell, Who.Mac, t0)
        s = ControlCore.begin(s, Rung.Switches, "mode.set.1", t0)!!
        s = ControlCore.begin(s, Rung.Shell, "adb.grant.2", t0)!!
        val stopped = ControlCore.stop(s)
        assertFalse(stopped.isActing)
        assertTrue(stopped.on.isEmpty())
        assertTrue(stopped.stopRequested)
        // Turning a rung on again clears the Stop flag.
        assertFalse(ControlCore.enable(stopped, Rung.Shell, Who.Owner, t0 + 5).stopRequested)
    }

    @Test fun disablingARungEndsItsActionsAndLeavesTheOthers() {
        var s = ControlCore.enable(ControlCore.enable(off, Rung.Switches, Who.Owner, t0), Rung.Home, Who.Owner, t0)
        s = ControlCore.begin(s, Rung.Switches, "mode.set.1", t0)!!
        s = ControlCore.begin(s, Rung.Home, "home.layout.2", t0)!!
        val after = ControlCore.disable(s, Rung.Switches)
        assertEquals(setOf("home.layout.2"), after.acting.keys)
    }

    @Test fun actionIdsAreShortMachineNames() {
        assertTrue(ControlCore.validActionId("adb.grant"))
        assertTrue(ControlCore.validActionId("mode.set_focus.12"))
        listOf("", "Adb", "adb grant", "adb\ngrant", "1adb", "a".repeat(49), "adb-grant", "adb/grant", "WhatsApp: hi").forEach { assertFalse(it, ControlCore.validActionId(it)) }
    }

    @Test fun theStateRoundTripsThroughItsFile() {
        var s = ControlCore.enable(off, Rung.Shell, Who.Mac, t0)
        s = ControlCore.enable(s, Rung.Switches, Who.Owner, t0)
        s = ControlCore.begin(s, Rung.Shell, "adb.grant.1", t0)!!
        assertEquals(s, ControlWire.fromJson(ControlWire.toJson(s)))
        assertEquals(s.copy(stopRequested = true), ControlWire.fromJson(ControlWire.toJson(s.copy(stopRequested = true))))
    }

    @Test fun aDamagedFileReadsAsEverythingOff() {
        assertEquals(off, ControlWire.fromJson("not json"))
        assertEquals(off, ControlWire.fromJson("{\"on\":{\"9\":{\"who\":\"owner\",\"since\":1,\"exp\":null}}}"))
        // An action id with text in it is dropped on read, so a hand-edited file cannot put a sentence in the chip or the audit.
        val hostile = "{\"acting\":{\"read my messages\":3}}"
        assertEquals(off, ControlWire.fromJson(hostile))
    }

    @Test fun theLauncherGetsSwitchesAndTimesOnly() {
        var s = ControlCore.enable(off, Rung.Shell, Who.Mac, t0)
        s = ControlCore.begin(s, Rung.Shell, "adb.grant.1", t0)!!
        val f = ControlWire.facts(s)
        assertEquals(setOf(3), f.rungs)
        assertTrue(f.acting)
        assertEquals(3, f.actingRung)
        assertEquals(t0 + AUTO_OFF_MS, f.expiresAtMs)
        assertFalse(f.stopRequested)
    }
}
