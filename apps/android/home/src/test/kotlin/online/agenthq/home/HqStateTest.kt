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
                    HqAgent(AgentState.WORKING, "First", "A", "1", "build", null),
                    HqAgent(AgentState.WAITING, "Second", "B", "2", "review", null),
                    HqAgent(AgentState.IDLE, "Third", null, "3", "ops", null),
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

    @Test fun readsWidgetFactsAndIgnoresMalformedEntries() {
        val json = """
            {
              "v": 1, "updatedAt": $now, "approvals": 1,
              "agents": [{"id":"h1","name":"Builder","lane":"claude-code","state":"waiting","task":"Fix","quota":"60% left"}],
              "approvalItems": [
                {"id":"val_1","helper":"reviewer","summary":"reviewer asks to use bash"},
                {"helper":"no id"}
              ],
              "approvalErrorAt": 42,
              "recentNotes": [
                {"path":"Notebooks/A.md","title":"A","folder":"Notebooks","modifiedAtMs":1000},
                {"title":"no path"}
              ],
              "calendarEvents": [
                {"startMs":2000,"endMs":3000,"allDay":false,"title":"Review"},
                {"title":"no start"}
              ]
            }
        """.trimIndent()
        val state = HqState.parse(json, now)!!
        assertEquals(listOf(HqApproval("val_1", "reviewer", "reviewer asks to use bash")), state.approvalItems)
        assertEquals(42L, state.approvalErrorAt)
        assertEquals(listOf(HqRecentNote("Notebooks/A.md", "A", "Notebooks", 1000L)), state.recentNotes)
        assertEquals(listOf(HqCalendarEvent(2000L, 3000L, false, "Review")), state.calendarEvents)
        assertEquals("claude-code", state.agents.single().harness)
        assertEquals("60% left", state.agents.single().quota)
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
