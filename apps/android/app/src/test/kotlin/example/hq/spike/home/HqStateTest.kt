package example.hq.spike.home

import example.hq.spike.home.HqState.AgentFact
import example.hq.spike.home.HqState.Bridge
import example.hq.spike.home.HqState.Scene
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Test

class HqStateTest {
    private val working = AgentFact("a", "Codex", "codex", HqState.STATE_WORKING, "Build")

    @Test fun sceneFollowsTheFacts() {
        assertEquals(Scene.Syncing, HqState(bridge = Bridge.Offline, agents = listOf(working)).scene())
        assertEquals(Scene.Syncing, HqState().scene())
        assertEquals(Scene.Busy, HqState(bridge = Bridge.Linked, agents = listOf(working)).scene())
        assertEquals(Scene.Climbing, HqState(bridge = Bridge.Linked, tasksRunning = 2).scene())
        assertEquals(Scene.Calm, HqState(bridge = Bridge.Linked).scene())
    }

    @Test fun jsonRoundTripsAndNeverCarriesNotificationText() {
        val s = HqState(Bridge.Linked, listOf(working), approvals = 2, newestApproval = "Deploy?", tasksRunning = 1, activeTitle = "Ship", updatedAtMs = 5L)
        assertEquals(s, HqState.fromJson(s.toJson()))
        assertFalse(s.toJson().contains("notification"))
    }

    @Test fun garbageReadsAsAnEmptyState() {
        assertEquals(HqState(), HqState.fromJson("not json"))
    }

    @Test fun agentStatusMapsToThreeStates() {
        assertEquals(HqState.STATE_WAITING, HqState.agentState("blocked"))
        assertEquals(HqState.STATE_WORKING, HqState.agentState("working"))
        assertEquals(HqState.STATE_IDLE, HqState.agentState("done"))
    }

    @Test fun controlFactsRoundTripAndOldJsonHasNone() {
        val c = HqState.ControlFacts(rungs = setOf(1, 3), acting = true, actingRung = 3, expiresAtMs = 99L, stopRequested = true)
        val s = HqState(Bridge.Linked, control = c, updatedAtMs = 5L)
        assertEquals(s, HqState.fromJson(s.toJson()))
        val o = org.json.JSONObject(s.toJson()).getJSONObject("control")
        assertEquals(true, o.getJSONObject("rungs").getBoolean("3"))
        assertEquals(false, o.getJSONObject("rungs").getBoolean("2"))
        // A state saved before the control object existed reads as everything off.
        assertEquals(HqState.ControlFacts(), HqState.fromJson("{\"v\":1,\"bridge\":\"linked\"}").control)
    }

    @Test fun controlFactsNeverCarryNotificationOrUsageWords() {
        val json = HqState(control = HqState.ControlFacts(rungs = setOf(1), acting = true, actingRung = 1)).toJson().lowercase()
        listOf("notification", "usage", "screen", "text").forEach { assertFalse(it, json.contains(it)) }
    }

    @Test fun theModeRoundTripsAndOldJsonReadsAsNormal() {
        val s = HqState(Bridge.Linked, control = HqState.ControlFacts(rungs = setOf(1), mode = "meeting"), updatedAtMs = 5L)
        assertEquals(s, HqState.fromJson(s.toJson()))
        assertEquals("meeting", org.json.JSONObject(s.toJson()).getJSONObject("control").getString("mode"))
        assertEquals("normal", HqState.fromJson("{\"v\":1,\"control\":{\"acting\":true}}").control.mode)
        assertEquals("normal", HqState().control.mode)
    }
}

class HqStateHeartbeatTest {
    private val base = HqState(updatedAtMs = 1_000_000L)

    @org.junit.Test
    fun unchangedStateIsNotRewrittenWithinTheHeartbeat() {
        org.junit.Assert.assertFalse(HqStateStore.needsWrite(base, base, base.updatedAtMs + HqStateStore.HEARTBEAT_MS - 1))
    }

    @org.junit.Test
    fun unchangedStateIsRestampedOnceTheHeartbeatPasses() {
        org.junit.Assert.assertTrue(HqStateStore.needsWrite(base, base, base.updatedAtMs + HqStateStore.HEARTBEAT_MS))
    }

    @org.junit.Test
    fun aChangeAlwaysWrites() {
        org.junit.Assert.assertTrue(HqStateStore.needsWrite(base, base.copy(approvals = 2), base.updatedAtMs + 1))
    }
}
