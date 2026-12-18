package online.agenthq.home

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

class HqStateTest {
    private val now = 1_800_000_000_000L

    private fun json(at: Long = now, version: Int = 1) = """
        {
          "v": $version, "bridge": "linked",
          "agents": [
            {"id":"1","name":"First","lane":"build","state":"working","task":"A"},
            {"id":"2","name":"Second","lane":"review","state":"waiting","task":"B"},
            {"id":"3","name":"Third","lane":"ops","state":"idle","task":null}
          ],
          "approvals": 2, "newestApproval": "Approval",
          "tasks": {"running":1,"activeTitle":"Private title"},
          "scene": "busy", "updatedAt": $at
        }
    """.trimIndent()

    @Test fun readsCountsAndSearchDetails() {
        assertEquals(
            HqState(
                2,
                listOf(
                    HqAgent(AgentState.WORKING, "First", "A"),
                    HqAgent(AgentState.WAITING, "Second", "B"),
                    HqAgent(AgentState.IDLE, "Third", null),
                ),
                now,
                activeTaskTitle = "Private title",
                newestApprovalTitle = "Approval",
                tasksRunning = 1,
            ),
            HqState.parse(json(), now),
        )
    }

    @Test fun acceptsVersionOnePayloadWithoutSearchDetails() {
        val minimal = """{"v":1,"updatedAt":$now,"approvals":0,"agents":[{"state":"idle"}]}"""
        assertEquals(HqState(0, listOf(HqAgent(AgentState.IDLE, null, null)), now), HqState.parse(minimal, now))
    }

    @Test fun rejectsOnlyOnceTimestampIsOlderThanTenMinutes() {
        assertNotNull(HqState.parse(json(now - TEN_MINUTES_MS), now))
        assertNull(HqState.parse(json(now - TEN_MINUTES_MS - 1), now))
    }

    @Test fun ignoresAbsentMalformedAndUnsupportedPayloads() {
        assertNull(HqState.parse(null, now))
        assertNull(HqState.parse("garbage", now))
        assertNull(HqState.parse("{}", now))
        assertNull(HqState.parse(json(version = 2), now))
        assertNull(HqState.parse(json().replace(now.toString(), "$now.5"), now))
        assertNull(HqState.parse(json().replace("waiting", "unknown"), now))
        assertNull(HqState.parse(json().replace("\"approvals\": 2", "\"approvals\": -2"), now))
    }
}
