package example.hq.spike.home

import example.hq.spike.calendar.CalendarInstance
import example.hq.spike.calendar.CalendarReader
import example.hq.spike.data.HqClient
import example.hq.spike.data.HqClient.InboxItem
import example.hq.spike.data.SANDBOX_GRANTS_SOURCE
import example.hq.spike.data.parseLaneReport
import example.hq.spike.ui.inbox.InboxSections
import example.hq.spike.ui.inbox.InboxWords
import java.time.ZoneId
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class HomeStateFactsTest {
    private fun inbox(
        id: String,
        title: String,
        description: String = "short body",
        actions: List<String> = listOf("approve", "reject"),
        source: String? = null,
        kind: String = "action_needed",
        approval: HqClient.ApprovalFacts? = null,
        dialog: HqClient.AlertDialog? = null,
        silenced: Boolean = false,
    ) = InboxItem(
        id = id, kind = kind, title = title, description = description, state = "pending",
        createdAt = "2026-12-19T08:00:00+00:00", link = null, sourceTask = source, valKind = kind,
        actions = actions, dialog = dialog, approval = approval, silenced = silenced,
    )

    @Test fun approvalRowsMapDoorAndSettleOnHelperAndTool() {
        val approval = inbox(
            "val_a", "HQ wants to run a command on laptop",
            approval = HqClient.ApprovalFacts("host_run", "{}", loses = false, verb = null),
        )
        val dialog = inbox(
            "val_b", "Helper 'reviewer' is waiting for you",
            actions = listOf("dismiss"), source = "session-supervisor",
            dialog = HqClient.AlertDialog("s-1", 4, "bash", "Run the tests?", "pytest", "Yes", false),
        )
        val sandbox = inbox(
            "val_c", "A helper wants to read /srv/work/app",
            source = SANDBOX_GRANTS_SOURCE,
            description = "Helper session hs-1 asked to read /srv/work/app.",
        )
        val update = inbox("val_d", "A note was saved", actions = emptyList(), kind = "value_item")
        val silent = approval.copy(id = "val_e", silenced = true)

        val rows = approvalItemsFromInbox(listOf(approval, dialog, sandbox, update, silent))
        assertEquals(listOf("val_a", "val_b", "val_c"), rows.map { it.id })
        assertEquals("HQ", rows[0].helper)
        assertEquals("HQ wants to use host_run", rows[0].summary)
        assertEquals("reviewer", rows[1].helper)
        assertTrue(rows[1].summary.startsWith("reviewer asks to use bash: Run the tests?"))
        assertEquals("A helper", rows[2].helper)
        assertTrue(rows[2].summary.contains("/srv/work/app"))
        assertTrue(rows.all { it.summary.length <= APPROVAL_SUMMARY_MAX })
    }

    @Test fun aCutOffRequestHqDidNotJudgeMayOnlyBeRefusedFromHome() {
        val long = approvalItem(inbox("val_long", "Publish a branch?", description = "Publishes " + "a very long branch name ".repeat(6), source = "session-publish"))!!
        assertTrue(long.summary.endsWith("…"))
        assertEquals("decline", long.reach)
        val short = approvalItem(inbox("val_short", "Publish a branch?", source = "session-publish"))!!
        assertNull(short.reach)
    }

    @Test fun approvalSummariesTruncateAtEightyCharactersAndRoutesAreDistinct() {
        val longQuestion = "Please let me rewrite " + "a very long file name ".repeat(8)
        val dialog = inbox(
            "val_long", "Harness session 'reviewer' is waiting for you",
            actions = listOf("dismiss"), source = "session-supervisor",
            dialog = HqClient.AlertDialog("s-1", 4, "edit", longQuestion, null, "Yes", false),
        )
        val row = approvalItem(dialog)!!
        assertEquals(APPROVAL_SUMMARY_MAX, row.summary.length)
        assertTrue(row.summary.endsWith("…"))
        assertEquals(ApprovalRoute.Dialog, approvalRoute(dialog))
        assertEquals(
            ApprovalRoute.Sandbox,
            approvalRoute(inbox("val_s", "A helper wants to read /srv/work/app", source = SANDBOX_GRANTS_SOURCE)),
        )
        assertEquals(
            ApprovalRoute.Approval,
            approvalRoute(inbox("val_a", "Delete 3 old backups?")),
        )
        assertNull(approvalRoute(inbox("val_u", "Saved", actions = emptyList(), kind = "value_item")))
    }

    @Test fun laneQuotaUsesServerTextThenPercentAndNeverPlaceholder() {
        val report = parseLaneReport(
            """
            {"enabled":true,"lanes":[
              {"lane":"copilot","confidence":"live","windows":[{"label":"month","used_percent":26,"remaining":"11100 of 15000 left"}]},
              {"lane":"claude","confidence":"stale","windows":[{"label":"week","used_percent":40}]},
              {"lane":"codex","confidence":"unknown","windows":[{"label":"week","used_percent":10}]},
              {"lane":"agy","confidence":"live","windows":[{"label":"day","used_percent":99,"expired":true}]}
            ]}
            """.trimIndent(),
        )
        assertEquals("11100 of 15000 left", report.lanes.first { it.lane == "copilot" }.windows.single().remaining)
        assertEquals("11100 of 15000 left", laneQuotaLabel(report, "github-copilot"))
        assertEquals("60% left", laneQuotaLabel(report, "claude-code"))
        assertNull(laneQuotaLabel(report, "codex"))
        assertNull(laneQuotaLabel(report, "antigravity"))
        assertNull(laneQuotaLabel(report, "opencode"))
        assertNull(laneQuotaLabel(null, "copilot"))
        assertNull(laneQuotaLabel(report.copy(enabled = false), "copilot"))
    }

    @Test fun recentNotesAreCappedSortedAndCarryNoBody() {
        val items = (0 until 5).map { i ->
            HqClient.NoteItem(
                path = "Notebooks/Projects/Agent-HQ/Note $i.md",
                title = if (i == 4) " ".repeat(3) else "Long title ".repeat(10) + i,
                preview = "body text never leaves here",
                mtime = "2026-12-19T0${i + 1}:00:00+00:00",
                pinned = i == 0,
            )
        }
        val rows = recentNotes(items)
        assertEquals(RECENT_NOTES_CAP, rows.size)
        assertEquals("Notebooks/Projects/Agent-HQ/Note 4.md", rows.first().path)
        assertEquals("Note 4", rows.first().title)
        assertTrue(rows.all { it.folder == "Projects › Agent-HQ" })
        assertTrue(rows.none { it.title.contains("body text") })
        assertTrue(rows.all { it.title.length <= RECENT_TITLE_MAX })
        assertTrue(rows[1].modifiedAtMs > 0L)
        assertEquals(rows.map { it.modifiedAtMs }.sortedDescending(), rows.map { it.modifiedAtMs })
        assertTrue(rows.first { it.path.endsWith("Note 1.md") }.title.endsWith("…"))
        assertTrue(rows.none { it.path.endsWith("Note 0.md") })
    }

    @Test fun calendarFactsKeepNextThreeUpcomingEventsOnly() {
        val now = 1_800_000_000_000L
        val end = now + 48 * 60 * 60 * 1000L
        val instances = listOf(
            CalendarInstance(1, "Past", now - 3_600_000L, now - 1_800_000L, false, "Cal", true),
            CalendarInstance(2, "Hidden", now + 60_000L, now + 120_000L, false, "Cal", false),
            CalendarInstance(3, "Next", now + 180_000L, now + 240_000L, false, "Cal", true),
            CalendarInstance(4, "All day", now - 60_000L, now + 86_400_000L, true, "Cal", true),
            CalendarInstance(5, "Later", now + 120_000L, now + 180_000L, false, "Cal", true),
            CalendarInstance(6, "Too far", end + 60_000L, end + 120_000L, false, "Cal", true),
            CalendarInstance(7, "Fourth", now + 300_000L, now + 360_000L, false, "Cal", true),
        )
        val rows = calendarFacts(instances, now, end)
        assertEquals(3, rows.size)
        assertEquals(listOf("All day", "Later", "Next"), rows.map { it.title })
    }

    @Test fun nextCalendarEventsStopsWhenPermissionIsMissing() {
        var asked = false
        val reader = object : CalendarReader {
            override fun hasPermission() = false
            override fun instances(fromMs: Long, toMs: Long): List<CalendarInstance> {
                asked = true
                return emptyList()
            }
        }
        assertTrue(nextCalendarEvents(reader, 1_800_000_000_000L, ZoneId.of("UTC")).isEmpty())
        assertEquals(false, asked)
    }

    @Test fun calendarEventsJsonRoundTrip() {
        val event = HqState.CalendarEvent(123L, 456L, false, "Review")
        val state = HqState(
            approvalItems = listOf(HqState.ApprovalItem("val_1", "HQ", "HQ wants to use host_run")),
            approvalErrorAt = 9L,
            recentNotes = listOf(HqState.RecentNote("Notebooks/A.md", "A", "Notebooks", 10L)),
            calendarEvents = listOf(event),
            agents = listOf(HqState.AgentFact("a", "Codex", "codex", HqState.STATE_WORKING, "Build", "60% left")),
            updatedAtMs = 5L,
        )
        val back = HqState.fromJson(state.toJson())
        assertEquals(state, back)
        val old = HqState.fromJson("""{"v":1,"bridge":"linked","updatedAt":5}""")
        assertNotNull(old)
        assertTrue(old.approvalItems.isEmpty() && old.recentNotes.isEmpty() && old.calendarEvents.isEmpty())
        assertEquals(0L, old.approvalErrorAt)
    }

    private fun askInbox(risk: String, quick: Boolean = true, status: String = "pending", id: String = "n_ask") = inbox(
        id, "ignored", actions = listOf("ask_answer", "snooze", "dismiss"), kind = "action_needed",
    ).copy(
        ask = example.hq.spike.data.AskFacts(
            askId = "ask-1", title = "Start 023 and 024 on the launcher", context = null, urgency = "now", risk = risk, confidence = null,
            status = status, snoozedUntil = null,
            questions = listOf(example.hq.spike.data.AskQuestion("next", "Next", "What next?", false, listOf(example.hq.spike.data.AskOption("a", "Go"), example.hq.spike.data.AskOption("b", "Wait")))),
            quick = if (quick) example.hq.spike.data.AskQuick("next", listOf(example.hq.spike.data.AskOption("a", "Go"), example.hq.spike.data.AskOption("b", "Wait"))) else null,
        ),
    )

    @Test fun theHomeScreenListsOnlyWhatTheInboxAsksFor() {
        val run = inbox("val_a", "HQ wants to run a command on laptop", approval = HqClient.ApprovalFacts("host_run", "{}", loses = false, verb = null))
        val items = listOf(
            run.copy(section = "needs"),
            run.copy(id = "val_b", section = "quiet"),
            run.copy(id = "val_c", section = "away"),
            run.copy(id = "val_d", sourceTask = InboxWords.TASK_REVIEW_SOURCE),
            askInbox("R0", id = "n_quiet").copy(section = "quiet"),
            askInbox("R0", id = "n_needs").copy(section = "needs"),
        )
        assertEquals(listOf("val_a"), approvalItemsFromInbox(items).map { it.id })
        assertEquals(listOf("n_needs"), askItemsFromInbox(items).map { it.id })
        assertEquals(listOf("val_a", "n_needs"), items.filter { InboxSections.asks(InboxWords.card(it)) }.map { it.id })
    }

    @Test fun anAskGetsButtonsOnlyWhenQuickAndLowRisk() {
        val rows = askItemsFromInbox(listOf(askInbox("R0"), askInbox("R2", id = "n2"), askInbox("R1", quick = false, id = "n3")))
        assertEquals(listOf("n_ask", "n2", "n3"), rows.map { it.id })
        assertEquals(listOf("a", "b"), rows[0].options.map { it.id })
        assertEquals("next", rows[0].questionId)
        assertTrue("a risky ask is never one tap", rows[1].options.isEmpty() && rows[1].questionId == null)
        assertTrue(rows[2].options.isEmpty())
    }

    @Test fun anAnsweredOrSilencedAskLeavesTheLauncher() {
        val rows = askItemsFromInbox(listOf(askInbox("R0", status = "answered"), askInbox("R0", id = "n2").copy(silenced = true), askInbox("R0", id = "n3")))
        assertEquals(listOf("n3"), rows.map { it.id })
    }

    @Test fun aQuestionPutOffLeavesTheLauncherUntilItsTimeComes() {
        val rows = askItemsFromInbox(listOf(askInbox("R0", status = "snoozed"), askInbox("R0", id = "n2", status = "parked")))
        assertEquals(listOf("n2"), rows.map { it.id })
    }

    @Test fun anAskIsNotAnApprovalRow() {
        assertTrue(approvalItemsFromInbox(listOf(askInbox("R0"))).isEmpty())
    }

    @Test fun askItemsRoundTripThroughTheLauncherJson() {
        val state = HqState(askItems = askItemsFromInbox(listOf(askInbox("R0"))), updatedAtMs = 5L)
        assertEquals(state.askItems, HqState.fromJson(state.toJson()).askItems)
    }
}
