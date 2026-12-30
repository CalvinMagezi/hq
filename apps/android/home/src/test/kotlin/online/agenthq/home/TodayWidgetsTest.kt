package online.agenthq.home

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class TodayWidgetsTest {
    private val now = 1_800_000_000_000L
    private val longText = "A very long sentence that keeps going ".repeat(10)

    private fun helper(state: AgentState, name: String, task: String? = "Build", quota: String? = "60% left") =
        HqAgent(state, name, task, id = "id-$name", harness = "claude-code", quota = quota)

    private val state = HqState(
        approvals = 2,
        agents = listOf(
            helper(AgentState.IDLE, "idle-1"),
            helper(AgentState.WAITING, "blocked-1"),
            helper(AgentState.WORKING, "working-1"),
            helper(AgentState.IDLE, "idle-2"),
            helper(AgentState.WAITING, "blocked-2"),
            helper(AgentState.WORKING, "working-2"),
        ),
        updatedAt = now,
        activeTaskTitle = "Ship",
        tasksRunning = 2,
        approvalItems = listOf(
            HqApproval("val_1", "HQ", "HQ wants to use host_run"),
            HqApproval("val_2", "reviewer", longText),
            HqApproval("val_3", "A helper", "A helper wants to read /srv/work/app"),
            HqApproval("val_4", "HQ", "Fourth should be dropped"),
        ),
        recentNotes = listOf(
            HqRecentNote("Notebooks/Projects/Agent-HQ/Plan.md", longText, "Projects › Agent-HQ", now - 5 * 60_000L),
            HqRecentNote("Notebooks/Inbox/A.md", "A", "Inbox", now - 3_600_000L),
            HqRecentNote("Notebooks/B.md", "B", "", now - 3 * 86_400_000L),
            HqRecentNote("Notebooks/C.md", "", "Notebooks", now - 10_000L),
            HqRecentNote("Notebooks/D.md", "D", "Notebooks", now - 20_000L),
        ),
        calendarEvents = listOf(
            HqCalendarEvent(now + 3_600_000L, now + 5_400_000L, false, "Later"),
            HqCalendarEvent(now + 60_000L, now + 120_000L, false, "Next"),
            HqCalendarEvent(now + 100L, now + 1_000L, true, "All day"),
            HqCalendarEvent(now + 7_200_000L, now + 9_000_000L, false, "Fourth"),
            HqCalendarEvent(now + 800L, now + 900L, false, "   "),
        ),
    )

    @Test fun unlockedRowsAreCappedOrderedAndTruncated() {
        val rows = todayWidgetRows(state, locked = false, now, TodayWidgetVisibility())!!
        assertEquals(2, rows.approvalCount)
        assertEquals(listOf("val_1", "val_2", "val_3"), rows.approvals.map { it.id })
        assertTrue(rows.approvals[1].summary.length <= APPROVAL_SUMMARY_MAX)
        assertTrue(rows.approvals[1].summary.endsWith("…"))
        assertEquals(listOf("blocked-1", "blocked-2", "idle-1", "working-1", "idle-2"), rows.helpers.map { it.label })
        assertEquals(HELPER_ROWS_CAP, rows.helpers.size)
        assertEquals(AgentState.WAITING, rows.helpers.first().state)
        assertNull(rows.taskLine)
        assertEquals(VAULT_ROWS_CAP, rows.vault.size)
        assertTrue(rows.vault[0].title.length <= WIDGET_TITLE_MAX)
        assertTrue(rows.vault[0].title.endsWith("…"))
        assertEquals(5L, rows.vault[0].ageMinutes)
        assertEquals("A", rows.vault[1].title)
        assertEquals("B", rows.vault[2].title)
        assertEquals("Notebooks", rows.vault[2].folder)
        assertEquals("C", rows.vault[3].title)
        assertEquals(listOf("All day", "Next", "Later"), rows.calendar.map { it.title })
        assertEquals(CALENDAR_ROWS_CAP, rows.calendar.size)
        assertEquals(rows.calendar.map { it.startMs }.sorted(), rows.calendar.map { it.startMs })
        assertTrue(rows.hasContent)
    }

    @Test fun lockedShowsOnlyTheApprovalCountAndNoDetailOrButtons() {
        val rows = todayWidgetRows(state, locked = true, now, TodayWidgetVisibility())!!
        assertEquals(2, rows.approvalCount)
        assertTrue(rows.approvals.isEmpty())
        assertFalse(rows.approvalFailed)
        assertTrue(rows.helpers.isEmpty())
        assertNull(rows.taskLine)
        assertTrue(rows.vault.isEmpty())
        assertTrue(rows.calendar.isEmpty())
        assertTrue(rows.hasContent)
    }

    @Test fun hidingWidgetsAndMissingOrStaleStateCollapseTheGroup() {
        val allHidden = TodayWidgetVisibility(TodayWidget.entries.toSet())
        val hidden = todayWidgetRows(state, locked = false, now, allHidden)!!
        assertFalse(hidden.hasContent)
        val withoutApprovals = todayWidgetRows(state, locked = false, now, TodayWidgetVisibility().toggle(TodayWidget.Approvals))!!
        assertEquals(0, withoutApprovals.approvalCount)
        assertTrue(withoutApprovals.approvals.isEmpty())
        assertTrue(withoutApprovals.hasContent)
        assertNull(todayWidgetRows(null, locked = false, now, TodayWidgetVisibility()))
        assertNull(todayWidgetRows(state, locked = false, now + TEN_MINUTES_MS + 1, TodayWidgetVisibility()))
    }

    @Test fun taskLineIsKeptOnlyWhenNoHelperCarriesATask() {
        val noHelperTasks = state.copy(agents = state.agents.map { it.copy(taskTitle = null) })
        val rows = todayWidgetRows(noHelperTasks, locked = false, now, TodayWidgetVisibility())!!
        assertEquals(TaskWidgetRow(2, "Ship"), rows.taskLine)
        val withoutTitle = noHelperTasks.copy(activeTaskTitle = null)
        assertEquals(TaskWidgetRow(2, null), todayWidgetRows(withoutTitle, locked = false, now, TodayWidgetVisibility())!!.taskLine)
        assertNull(todayWidgetRows(state, locked = false, now, TodayWidgetVisibility())!!.taskLine)
        assertNull(todayWidgetRows(noHelperTasks, locked = true, now, TodayWidgetVisibility())!!.taskLine)
    }

    @Test fun approvalFailureShowsOnlyWhenUnlockedAndOnlyWhilePending() {
        val failed = state.copy(approvalErrorAt = now - 1_000L)
        assertTrue(todayWidgetRows(failed, locked = false, now, TodayWidgetVisibility())!!.approvalFailed)
        assertFalse(todayWidgetRows(failed, locked = true, now, TodayWidgetVisibility())!!.approvalFailed)
        val quiet = state.copy(approvals = 0, approvalErrorAt = now - 1_000L)
        assertFalse(todayWidgetRows(quiet, locked = false, now, TodayWidgetVisibility())!!.approvalFailed)
    }

    @Test fun verdictBroadcastCarriesOnlyTheIdAndVerdict() {
        val approve = approvalBroadcast("val_9", ApprovalVerdict.Approve)
        assertEquals("online.agenthq.app", approve.targetPackage)
        assertEquals(APPROVAL_VERDICT_ACTION, approve.action)
        assertEquals(mapOf(APPROVAL_ID_EXTRA to "val_9", APPROVAL_VERDICT_EXTRA to "approve"), approve.extras)
        val deny = approvalBroadcast("val_9", ApprovalVerdict.Deny)
        assertEquals("deny", deny.extras[APPROVAL_VERDICT_EXTRA])
        assertEquals(setOf(APPROVAL_ID_EXTRA, APPROVAL_VERDICT_EXTRA), deny.extras.keys)
        assertEquals("hq://notes/Notebooks/My%20Note.md", noteHqLink("Notebooks/My Note.md"))
        assertEquals("hq://helpers/hs-1", helperHqLink("hs-1"))
        assertEquals("hq://helpers", helperHqLink(null))
    }

    private val quickAsk = HqAsk("n1", "Start 023 and 024 on the launcher", "next", listOf(HqAskChoice("a", "Go"), HqAskChoice("b", "Wait"), HqAskChoice("c", "Never")))

    @Test fun anAskRowCarriesAtMostTwoChoicesAndOnlyWithAQuestion() {
        val rows = askWidgetRows(listOf(quickAsk, HqAsk("n2", "A longer question", null, emptyList()), HqAsk("n3", "Needs the card", null, listOf(HqAskChoice("x", "X")))))
        assertEquals(listOf("a", "b"), rows[0].choices.map { it.id })
        assertTrue(rows[1].choices.isEmpty())
        assertTrue("without a question id the row only opens HQ", rows[2].choices.isEmpty())
        assertEquals(3, askWidgetRows(List(5) { quickAsk.copy(id = "n$it") }).size)
    }

    @Test fun asksShowOnTheApprovalsWidgetOnlyWhenUnlocked() {
        val withAsk = state.copy(askItems = listOf(quickAsk))
        assertEquals(1, todayWidgetRows(withAsk, locked = false, now, TodayWidgetVisibility())!!.asks.size)
        assertTrue(todayWidgetRows(withAsk, locked = true, now, TodayWidgetVisibility())!!.asks.isEmpty())
    }

    @Test fun theApprovalsCountLeavesOutTheQuestions() {
        val withAsks = state.copy(approvals = 3, askItems = listOf(quickAsk, quickAsk.copy(id = "n2")))
        assertEquals(1, todayWidgetRows(withAsks, locked = false, now, TodayWidgetVisibility())!!.approvalCount)
        val onlyAsks = state.copy(approvals = 1, approvalItems = emptyList(), askItems = listOf(quickAsk))
        val rows = todayWidgetRows(onlyAsks, locked = false, now, TodayWidgetVisibility())!!
        assertEquals("a question is not an approval", 0, rows.approvalCount)
        assertTrue(rows.hasContent)
    }

    @Test fun anAskBroadcastCarriesOnlyTheIdAndTheOption() {
        val b = askBroadcast("n1", "a")
        assertEquals("online.agenthq.app", b.targetPackage)
        assertEquals(APPROVAL_VERDICT_ACTION, b.action)
        assertEquals(mapOf(APPROVAL_ID_EXTRA to "n1", ASK_OPTION_EXTRA to "a"), b.extras)
    }

    @Test fun askItemsSurviveTheStateJson() {
        val json = """{"v":1,"approvals":1,"updatedAt":$now,"agents":[],
            "askItems":[{"id":"n1","title":"Pick","questionId":"next","options":[{"id":"a","label":"Go"}]},{"id":"","title":"drop"}]}"""
        val parsed = HqState.parse(json)!!
        assertEquals(listOf(HqAsk("n1", "Pick", "next", listOf(HqAskChoice("a", "Go")))), parsed.askItems)
    }

    @Test fun aCardHqJudgedKeepsItsWholeLineAndItsWord() {
        val whole = "Claude wants to run task_delete " + "x".repeat(200)
        val judged = state.copy(approvalItems = listOf(HqApproval("val_9", "HQ", whole, "decline"), HqApproval("val_8", "HQ", longText)))
        val rows = todayWidgetRows(judged, locked = false, now, TodayWidgetVisibility())!!.approvals
        // What HQ judged is shown whole (within the line it sent), so allowing it is allowing what was read.
        assertEquals(whole, rows[0].summary)
        assertEquals("decline", rows[0].reach)
        // A card it did not judge keeps the short summary and both buttons.
        assertTrue(rows[1].summary.length <= APPROVAL_SUMMARY_MAX)
        assertNull(rows[1].reach)
    }

    @Test fun theLaunchersWordIsReadFromTheStateAndAnUnknownWordIsDropped() {
        val json = """{"v":1,"bridge":"linked","agents":[],"approvals":2,"updatedAt":$now,
            "approvalItems":[{"id":"a","helper":"HQ","summary":"s","reach":"open"},{"id":"b","helper":"HQ","summary":"s","reach":"sure"},{"id":"c","helper":"HQ","summary":"s"}]}"""
        val parsed = HqState.parse(json)!!
        assertEquals(listOf("open", null, null), parsed.approvalItems.map { it.reach })
    }
}
