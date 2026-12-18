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
}
