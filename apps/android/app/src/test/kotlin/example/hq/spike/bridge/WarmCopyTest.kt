package example.hq.spike.bridge

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The warm copy of a shown HQ (crates/hq-cli/src/commands/bridge_warm.rs). */
class WarmCopyTest {
    private fun fold(vararg events: BridgeEvent, from: BridgeState = BridgeState(running = true)) =
        events.fold(from) { s, e -> BridgeReducer.reduce(s, e, 1_000_000L) }

    @Test fun theCommandIsTheOneHqReads() {
        assertEquals("warm_pull", JSONObject(BridgeWire.warmPull()).getString("cmd"))
    }

    @Test fun aNewerCopyIsAskedForOnlyWhereItCostsNothing() {
        assertTrue(WarmRhythm.wantsFresh(metered = false))
        assertFalse(WarmRhythm.wantsFresh(metered = true))
        assertFalse(WarmRhythm.wantsFresh(metered = null))
        assertFalse(JSONObject(BridgeWire.warmPull()).has("fresh"))
        assertTrue(JSONObject(BridgeWire.warmPull(true)).getBoolean("fresh"))
    }

    @Test fun whyNoNewerCopyWasMadeIsKept() {
        val e = BridgeWire.parse("""{"event":"warm_copy","name":"a.hqbak","size":1,"modified":5,"new":false,"held":"mobile_data"}""") as BridgeEvent.WarmCopy
        assertEquals("mobile_data", fold(e).warm?.held)
    }

    @Test fun aHeldCopyIsReadAndShownWithItsAge() {
        val e = BridgeWire.parse("""{"event":"warm_copy","name":"hq-backup-20261221T080000Z.hqbak","size":4096,"modified":1000,"new":true}""") as BridgeEvent.WarmCopy
        assertEquals(1000L, e.modified)
        assertTrue(e.new)
        val s = fold(e)
        assertEquals("hq-backup-20261221T080000Z.hqbak", s.warm?.name)
        assertEquals(1000L, s.warm?.modifiedSec)
        assertNull(s.warm?.error)
    }

    @Test fun aFailedPullKeepsTheCopyThatIsHeldAndSaysWhy() {
        val held = fold(BridgeEvent.WarmCopy("a.hqbak", 1, 500, true))
        val s = fold(BridgeEvent.Failed("warm_pull", "the hub did not answer in time"), from = held)
        assertEquals("a.hqbak", s.warm?.name)
        assertEquals("the hub did not answer in time", s.warm?.error)
        // A later good pull clears the trouble.
        assertNull(fold(BridgeEvent.WarmCopy("b.hqbak", 1, 900, true), from = s).warm?.error)
    }

    @Test fun theRhythmPullsOnAChargerOrAnUnmeteredNetworkOnly() {
        assertTrue(WarmRhythm.allowed(charging = true, metered = true))
        assertTrue(WarmRhythm.allowed(charging = false, metered = false))
        assertFalse(WarmRhythm.allowed(charging = false, metered = true))
        assertFalse(WarmRhythm.allowed(charging = null, metered = null))
        assertTrue(WarmRhythm.nextWaitMs(ran = false) < WarmRhythm.nextWaitMs(ran = true))
    }

    @Test fun anAgeIsSaidInPlainWords() {
        val now = 10_000_000_000L
        val at = now / 1000
        assertEquals("less than a minute old", Takeover.ageWords(at - 20, now))
        assertEquals("9 minutes old", Takeover.ageWords(at - 9 * 60, now))
        assertEquals("3 hours old", Takeover.ageWords(at - 3 * 3600, now))
        assertEquals("3 days old", Takeover.ageWords(at - 3 * 86_400, now))
        assertEquals("less than a minute old", Takeover.ageWords(at + 500, now))
    }
}
