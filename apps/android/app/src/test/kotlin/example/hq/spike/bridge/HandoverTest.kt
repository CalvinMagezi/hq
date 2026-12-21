package example.hq.spike.bridge

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The planned move of HQ between two phones (crates/hq-cli/src/commands/bridge_handover.rs). */
class HandoverTest {
    private fun fold(vararg events: BridgeEvent, from: BridgeState = BridgeState(running = true)) =
        events.fold(from) { s, e -> BridgeReducer.reduce(s, e, 1_000_000L) }

    @Test fun theCommandsAreTheOnesHqReads() {
        val ask = JSONObject(BridgeWire.handoverRequest("abc"))
        assertEquals("handover_request", ask.getString("cmd"))
        assertEquals("abc", ask.getString("id"))
        val yes = JSONObject(BridgeWire.handoverReady(true))
        assertEquals("handover_ready", yes.getString("cmd"))
        assertTrue(yes.getBoolean("ok"))
        val no = JSONObject(BridgeWire.handoverReady(false, "HQ would not stop."))
        assertFalse(no.getBoolean("ok"))
        assertEquals("HQ would not stop.", no.getString("reason"))
    }

    @Test fun anAskAndItsAnswerAreRead() {
        assertTrue(BridgeWire.parse("""{"event":"handover_asked"}""") is BridgeEvent.HandoverAsked)
        val r = BridgeWire.parse("""{"event":"handover_result","ok":false,"reason":"not running HQ"}""") as BridgeEvent.HandoverResult
        assertFalse(r.ok)
        assertEquals("not running HQ", r.reason)
    }

    @Test fun aGoodAnswerIsGrantedAndARefusalKeepsItsReason() {
        assertEquals(HandoverState.Granted, fold(BridgeEvent.HandoverResult(true, "")).handover)
        val refused = fold(BridgeEvent.HandoverResult(false, "That phone is not running HQ.")).handover
        assertEquals("That phone is not running HQ.", (refused as HandoverState.Refused).why)
        val blank = fold(BridgeEvent.HandoverResult(false, "")).handover as HandoverState.Refused
        assertEquals("That phone would not let go of HQ.", blank.why)
    }

    @Test fun anErrorFromTheAskIsARefusal() {
        val s = fold(BridgeEvent.Failed("handover_request", "that phone has not agreed to hand its HQ over"))
        assertEquals("that phone has not agreed to hand its HQ over", (s.handover as HandoverState.Refused).why)
    }

    @Test fun aSecondPullIsTellableFromTheFirst() {
        val first = fold(BridgeEvent.WarmCopy("a.hqbak", 1, 500, true))
        val second = fold(BridgeEvent.WarmCopy("a.hqbak", 1, 500, false), from = first)
        assertTrue(second.warm!!.seq > first.warm!!.seq)
    }

    @Test fun onlyAPhoneRunningHqCanLetGo() {
        assertTrue(Handover.isActive("active\n"))
        assertFalse(Handover.isActive("standby"))
        assertFalse(Handover.isActive(null))
    }
}

/** What the shown hub's watch tells the app (crates/hq-cli/src/commands/bridge_watch.rs). */
class HubAdviceTest {
    private fun fold(vararg events: BridgeEvent, from: BridgeState = BridgeState(running = true)) =
        events.fold(from) { s, e -> BridgeReducer.reduce(s, e, 1_000_000L) }

    @Test fun anAdviceIsReadShownAndWithdrawn() {
        val e = BridgeWire.parse("""{"event":"hub_advice","move":"hand_over","why":"hub_low_battery","text":"The other phone is low."}""") as BridgeEvent.HubAdvice
        val shown = fold(e)
        assertEquals(HubAdviceNow("hand_over", "The other phone is low."), shown.advice)
        val gone = BridgeWire.parse("""{"event":"hub_advice","move":"none"}""") as BridgeEvent.HubAdvice
        assertNull(fold(gone, from = shown).advice)
    }

    @Test fun stoppingTheShownHqDropsItsAdvice() {
        val shown = fold(BridgeEvent.HubAdvice("take_over", "hub_silent", "Not answering."))
        assertNull(fold(BridgeEvent.FollowStopped(true), from = shown).advice)
    }

    @Test fun aPhoneSaysGoodbyeOnlyWhenKnownFlatAndUnplugged() {
        assertTrue(PowerWatcher.flat(5, false))
        assertFalse(PowerWatcher.flat(6, false))
        assertFalse(PowerWatcher.flat(3, true))
        assertFalse(PowerWatcher.flat(3, null))
        assertFalse(PowerWatcher.flat(null, false))
        assertEquals("""{"battery_percent":4,"on_charger":false,"goodbye":true,"at":7}""", PowerWatcher.report(4, false, 7, goodbye = true))
        assertEquals("""{"battery_percent":15,"on_charger":false,"at":7}""", PowerWatcher.report(15, false, 7))
    }
}
