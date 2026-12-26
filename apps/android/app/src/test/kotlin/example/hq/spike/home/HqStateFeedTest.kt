package example.hq.spike.home

import example.hq.spike.capture.TaskLine
import example.hq.spike.data.HqClient
import example.hq.spike.data.helperRows
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** The launcher must keep its approvals when one of HQ's lists is slow or fails. */
@RunWith(RobolectricTestRunner::class)
class HqStateFeedTest {
    private val before = HqState(
        bridge = HqState.Bridge.Linked,
        approvals = 2,
        agents = listOf(HqState.AgentFact("s1", "Old helper", "claude", HqState.agentState("working"), null, null)),
        tasksRunning = 3,
        activeTitle = "Old task",
    )

    private fun helpers(): List<HqClient.HelperRow> = helperRows("""{"sessions":[{"id":"s2","label":"New helper","harness":"codex","status":"running","agent_status":"working"}]}""")

    private fun facts(helpers: List<HqClient.HelperRow>?, tasks: Pair<List<TaskLine>, Int>?) = HqStateFeed.Facts(helpers, tasks, null, null)

    @Test
    fun aFailedHelperListKeepsTheLastOneAndStaysLinked() {
        val after = HqStateFeed.merged(before, facts(null, listOf(TaskLine("t", "HQ-1", "New task")) to 1), emptyList())
        assertEquals(HqState.Bridge.Linked, after.bridge)
        assertEquals(before.agents, after.agents)
        assertEquals(1, after.tasksRunning)
        assertEquals("New task", after.activeTitle)
        assertEquals(2, after.approvals)
    }

    @Test
    fun aFailedTaskListKeepsTheCount() {
        val after = HqStateFeed.merged(before, facts(helpers(), null), emptyList())
        assertEquals(HqState.Bridge.Linked, after.bridge)
        assertEquals(listOf("s2"), after.agents.map { it.id })
        assertEquals(3, after.tasksRunning)
        assertEquals("Old task", after.activeTitle)
    }

    @Test
    fun offlineOnlyWhenNeitherListAnswered() {
        val after = HqStateFeed.merged(before, facts(null, null), emptyList())
        assertEquals(HqState.Bridge.Offline, after.bridge)
        assertEquals(before.agents, after.agents)
    }
}
