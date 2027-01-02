package example.hq.spike.bridge

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Showing another paired phone's HQ. Each line is one `hq bridge run` prints (crates/hq-cli/src/commands/bridge_follow.rs). */
class FollowWireTest {
    private val now = 1_000_000L
    private val hub = "ab".repeat(32)
    private fun fold(vararg events: BridgeEvent, from: BridgeState = BridgeState(running = true)) =
        events.fold(from) { s, e -> BridgeReducer.reduce(s, e, now) }

    @Test fun theCommandsAreTheOnesHqReads() {
        val allow = JSONObject(BridgeWire.followAllow(hub, true))
        assertEquals("follow_allow", allow.getString("cmd"))
        assertEquals(hub, allow.getString("id"))
        assertTrue(allow.getBoolean("allow"))
        assertFalse(JSONObject(BridgeWire.followAllow(hub, false)).getBoolean("allow"))
        val ask = JSONObject(BridgeWire.followRequest(hub))
        assertEquals("follow_request", ask.getString("cmd"))
        assertEquals(hub, ask.getString("id"))
        assertEquals("follow_stop", JSONObject(BridgeWire.followStop()).getString("cmd"))
    }

    @Test fun theSignInIsReadButNeverPrinted() {
        val e = BridgeWire.parse("""{"event":"follow_given","port":47123,"token":"web-secret"}""") as BridgeEvent.FollowGiven
        assertEquals(47123, e.port)
        assertEquals("web-secret", e.token)
        assertFalse(e.toString().contains("web-secret"))
    }

    @Test fun asking_then_given_shows_the_port_and_keeps_the_token_out_of_state() {
        val asking = fold(from = BridgeState(running = true, follow = FollowState.Asking(hub)))
        val showing = fold(BridgeEvent.FollowGiven(47123, "web-secret"), from = asking)
        assertEquals(FollowState.Showing(hub, 47123), showing.follow)
        assertFalse(showing.toString().contains("web-secret"))
    }

    @Test fun howTheHubIsReachedIsKeptUntilItIsNoLongerShown() {
        val e = BridgeWire.parse("""{"event":"follow_link","path":"relay","relay":"relay.example.com","rtt_ms":340,"heard_secs":null}""")
        assertEquals(BridgeEvent.FollowLink("relay", 340, null), e)
        val showing = fold(e!!)
        assertEquals(e, showing.link)
        assertNull(fold(BridgeEvent.FollowStopped(true), from = showing).link)
    }

    @Test fun anAnswerThatFailsEndsTheAsking() {
        val s = fold(
            BridgeEvent.Failed("follow_request", "that device has not agreed to show its HQ here yet"),
            from = BridgeState(running = true, follow = FollowState.Asking(hub)),
        )
        assertEquals(FollowState.Failed("that device has not agreed to show its HQ here yet"), s.follow)
    }

    @Test fun stopAndAllowedUpdateTheState() {
        val showing = BridgeState(running = true, follow = FollowState.Showing(hub, 1))
        assertEquals(FollowState.Idle, fold(BridgeEvent.FollowStopped(true), from = showing).follow)
        val allowed = fold(BridgeEvent.FollowAllowed(hub, true, true))
        assertEquals(setOf(hub), allowed.followers)
        assertTrue(fold(BridgeEvent.FollowAllowed(hub, false, true), from = allowed).followers.isEmpty())
    }

    @Test fun lettingADeviceSeeHowThisPhoneIsIsItsOwnListAndCommand() {
        val cmd = JSONObject(BridgeWire.factsAllow(hub, true))
        assertEquals("facts_allow", cmd.getString("cmd"))
        assertEquals(hub, cmd.getString("id"))
        assertTrue(cmd.getBoolean("allow"))
        val e = BridgeWire.parse("""{"event":"facts_allowed","id":"$hub","allow":true,"restart":true}""") as BridgeEvent.FactsAllowed
        val seen = fold(e)
        assertEquals(setOf(hub), seen.factsPeers)
        assertTrue(seen.followers.isEmpty())
        assertTrue(fold(BridgeEvent.FactsAllowed(hub, false, true), from = seen).factsPeers.isEmpty())
    }

    @Test fun lettingADeviceSeeTheAppsIsASeparateListFromHowThisPhoneIs() {
        val cmd = JSONObject(BridgeWire.appsAllow(hub, true))
        assertEquals("apps_allow", cmd.getString("cmd"))
        assertEquals(hub, cmd.getString("id"))
        assertTrue(cmd.getBoolean("allow"))
        val e = BridgeWire.parse("""{"event":"apps_allowed","id":"$hub","allow":true,"restart":true}""") as BridgeEvent.AppsAllowed
        val seen = fold(e)
        assertEquals(setOf(hub), seen.appsPeers)
        assertTrue(seen.factsPeers.isEmpty())
        assertTrue(fold(BridgeEvent.AppsAllowed(hub, false, true), from = seen).appsPeers.isEmpty())
    }

    @Test fun lettingADeviceSwitchTheHotspotIsItsOwnList() {
        val cmd = JSONObject(BridgeWire.hotspotAllow(hub, true))
        assertEquals("hotspot_allow", cmd.getString("cmd"))
        assertEquals(hub, cmd.getString("id"))
        val e = BridgeWire.parse("""{"event":"hotspot_allowed","id":"$hub","allow":true,"restart":true}""") as BridgeEvent.HotspotAllowed
        val seen = fold(e)
        assertEquals(setOf(hub), seen.hotspotPeers)
        assertTrue(seen.appsPeers.isEmpty() && seen.factsPeers.isEmpty())
        assertTrue(fold(BridgeEvent.HotspotAllowed(hub, false, true), from = seen).hotspotPeers.isEmpty())
    }

    @Test fun whenTheChildEndsAShownPortIsAskedForAgain() {
        val s = BridgeReducer.stopped(BridgeState(running = true, follow = FollowState.Showing(hub, 47123)))
        assertEquals(FollowState.Asking(hub), s.follow)
        assertEquals(FollowState.Idle, BridgeReducer.stopped(BridgeState(follow = FollowState.Idle)).follow)
    }

    @Test fun theSessionHoldsNothingUntilGiven() {
        FollowSession.clear()
        assertNull(FollowSession.origin())
        assertNull(FollowSession.token())
        FollowSession.set(47123, "web-secret")
        assertEquals("http://127.0.0.1:47123", FollowSession.origin())
        assertEquals("web-secret", FollowSession.token())
        FollowSession.clear()
        assertNull(FollowSession.origin())
    }

    @Test fun onlySixtyFourHexDigitsAreADeviceId() {
        assertTrue(BridgeSupervisor.isDeviceId(hub))
        assertTrue(BridgeSupervisor.isDeviceId(hub.uppercase()))
        assertFalse(BridgeSupervisor.isDeviceId(hub.dropLast(1)))
        assertFalse(BridgeSupervisor.isDeviceId("$hub; rm"))
        assertFalse(BridgeSupervisor.isDeviceId("g".repeat(64)))
    }
}
