package example.hq.spike.ui.tasks

import example.hq.spike.data.HqClient.TaskItem
import java.time.LocalDate
import java.time.LocalDateTime
import java.util.Locale
import org.junit.Before
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import example.hq.spike.testing.testWords

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class TasksLogicTest {
    private val today = LocalDate.of(2026, 10, 21)

    @Before fun words() = Locale.setDefault(Locale.ENGLISH)

    private fun task(
        id: String, status: String = "to_do", priority: String? = null, due: String? = null, start: String? = null, updated: String = "2026-10-01 10:00:00",
        reason: String? = null, readyAt: String? = null, steps: Pair<Int, Int> = 0 to 0, parent: String? = null,
    ) = TaskItem(id, "T-$id", "Task $id", "", status, priority, due, start, emptyList(), emptyList(), parent, steps.second, steps.first, reason, readyAt, updated)

    @Test fun todayHoldsWhatWaitsOnYouWhatIsGoingAndWhatIsDue() {
        val tasks = listOf(
            task("a", "blocked"), task("b", "ready_for_review"), task("c", "in_progress"), task("d", due = "2026-10-21"), task("e", start = "2026-10-20"),
            task("f", due = "2026-10-30"), task("g", "complete"), task("h", parent = "a"),
        )
        val groups = TasksLogic.today(testWords(), tasks, today)
        assertEquals(listOf("Waiting on you", "In progress", "Due or starting today"), groups.map { it.title })
        assertEquals(listOf("a", "b"), groups[0].tasks.map { it.id }.sorted())
        assertEquals(listOf("d", "e"), groups[2].tasks.map { it.id }.sorted())
    }

    @Test fun whatIsTypedInOnePlaceSurvivesOpeningAnother() {
        val d = TaskDetail(task("a"), drafts = mapOf("" to "a comment I was typing"))
        assertEquals("a comment I was typing", d.draft)
        val status = d.copy(prompt = "status")
        assertEquals("the status sheet has its own empty box", "", status.draft)
        assertEquals("a comment I was typing", status.copy(prompt = null).draft)
        val sub = d.copy(prompt = "sub", drafts = d.drafts + ("sub" to "Map the screens"))
        assertEquals("Map the screens", sub.draft)
    }

    @Test fun aNewTaskKeepsItsKeyAcrossATryAndARetry() {
        val q = QuickState(text = "Pay the invoice")
        assertEquals(q.key, q.copy(saving = true).copy(saving = false, error = "Could not add it.").key)
        assertTrue(QuickState().key != QuickState().key)
    }

    @Test fun priorityThenOldestOrdersARow() {
        val tasks = listOf(task("old", updated = "2026-09-01 00:00:00"), task("high", priority = "high", updated = "2026-10-10 00:00:00"), task("new", updated = "2026-10-11 00:00:00"))
        assertEquals(listOf("high", "old", "new"), tasks.sortedWith(TasksLogic.byUrgency).map { it.id })
    }

    @Test fun upcomingGroupsByDayThenLaterThenNoDate() {
        val tasks = listOf(
            task("a", start = "2026-10-22"), task("b", due = "2026-10-23"), task("c", due = "2026-10-23"), task("d", due = "2026-12-01"), task("e"), task("f", "in_progress", due = "2026-10-21"),
        )
        val g = TasksLogic.upcoming(testWords(), tasks, today)
        assertEquals("Tomorrow · Thu, Oct 22", g[0].title)
        assertEquals("Fri, Oct 23", g[1].title)
        assertEquals(2, g[1].tasks.size)
        assertEquals("Later", g[2].title)
        assertEquals(1, g[2].count)
        assertEquals("No date", g[3].title)
        assertEquals(1, g[3].count)
        assertTrue(g.none { grp -> grp.tasks.any { it.id == "f" } })
    }

    @Test fun rowsSayStuckAndReadyInTheBoardsWords() {
        val stuck = TasksLogic.meta(testWords(), task("a", "blocked", reason = "needs a reboot window"), today, LocalDateTime.of(2026, 10, 2, 0, 0))
        assertEquals("Stuck · needs a reboot window", stuck.joinToString("") { it.text })
        assertTrue(stuck[0].amber && stuck[0].bold)
        val ready = TasksLogic.meta(testWords(), task("b", "ready_for_review", readyAt = "2026-10-21 09:00:00"), today, LocalDateTime.of(2026, 10, 21, 12, 0))
        assertEquals("Ready to check · 3\u00A0h\u00A0ago", ready.joinToString("") { it.text })
    }

    @Test fun anUntouchedRowEndsWithOldUnlessItAlreadySaysHowLong() {
        val now = LocalDateTime.of(2026, 10, 21, 12, 0)
        fun line(t: TaskItem) = TasksLogic.meta(testWords(), t, today, now).joinToString("") { it.text }
        assertEquals("High · Old", line(task("a", priority = "high", updated = "2026-09-01 00:00:00")))
        assertEquals("Old", line(task("b", updated = "2026-09-01 00:00:00")))
        assertEquals("", line(task("c", updated = "2026-10-21 00:00:00")))
        assertEquals("Ready to check · 50\u00A0d\u00A0ago", line(task("d", "ready_for_review", updated = "2026-09-01 00:00:00", readyAt = "2026-09-01 12:00:00")))
        assertEquals("due tomorrow", line(task("f", due = "2026-10-22", updated = "2026-09-01 00:00:00")))
        assertEquals("Ready to check · Old", line(task("e", "ready_for_review", updated = "2026-09-01 00:00:00")))
    }

    @Test fun aDateInAnotherYearSaysTheYear() {
        assertEquals("due Jan 9, 2027", TasksLogic.dueWords(testWords(), "2027-01-09", today))
    }

    @Test fun anOrdinaryRowShowsPriorityDueAndSteps() {
        val m = TasksLogic.meta(testWords(), task("c", "in_progress", priority = "high", due = "2026-10-24", steps = 1 to 3), today, LocalDateTime.of(2026, 10, 2, 0, 0))
        assertEquals("High · due Saturday · 1\u00A0of\u00A03\u00A0sub-tasks\u00A0done", m.joinToString("") { it.text })
        assertEquals("due Oct 30", TasksLogic.dueWords(testWords(), "2026-10-30", today))
        assertEquals("due today", TasksLogic.dueWords(testWords(), "2026-10-21", today))
        assertNull(TasksLogic.dueWords(testWords(), null, today))
    }

    @Test fun quickAddReadsWordsWhereverTheyStand() {
        val q = QuickAdd.parse(testWords(), "Check Samsung battery whitelist tomorrow !high #inbox", today)
        assertEquals("Check Samsung battery whitelist", q.title)
        assertEquals("high", q.priority)
        assertEquals(LocalDate.of(2026, 10, 22), q.startDate)
        assertEquals("inbox", q.initiative)
        assertEquals(listOf("Tomorrow", "High", "Inbox"), q.understood.map { it.label })
    }

    @Test fun nextWeekIsTheNextMondayAndOtherWordsStayInTheTitle() {
        val q = QuickAdd.parse(testWords(), "tell the team next week about it", today)
        assertEquals("tell the team about it", q.title)
        assertEquals(LocalDate.of(2026, 10, 26), q.startDate)
        assertEquals("Next week", q.understood.single().label)
        assertEquals("Call mum!", QuickAdd.parse(testWords(), "Call mum!", today).title)
        assertNull(QuickAdd.parse(testWords(), "plain", today).priority)
    }

    @Test fun aLongWaitingGroupKeepsEveryTaskButAsksToShowOnlyTheFirstFive() {
        val tasks = (1..74).map { task("r$it", "ready_for_review") }
        val waiting = TasksLogic.today(testWords(), tasks, today).first()
        assertEquals(74, waiting.tasks.size)
        assertEquals(TasksLogic.WAITING_PREVIEW, waiting.preview)
        // No backlog number on the heading.
        assertEquals(false, waiting.badge)
        assertEquals(null, TasksLogic.today(testWords(), listOf(task("c", "in_progress")), today).first().preview)
    }

    @Test fun aToDoOnTheTodayListSaysWhyItIsThere() {
        assertEquals("starts today", TasksLogic.startedWords(testWords(), task("a", start = "2026-10-21", due = "2026-12-06"), today))
        assertEquals("started Oct 1", TasksLogic.startedWords(testWords(), task("b", start = "2026-10-01"), today))
        assertNull(TasksLogic.startedWords(testWords(), task("c", start = "2026-10-21", due = "2026-10-21"), today))
        assertNull(TasksLogic.startedWords(testWords(), task("d", "in_progress", start = "2026-10-01"), today))
        assertNull(TasksLogic.startedWords(testWords(), task("e", start = "2026-10-30"), today))
        assertNull(TasksLogic.startedWords(testWords(), task("f"), today))
        // Overdue says so already in the due words.
        assertNull(TasksLogic.startedWords(testWords(), task("g", start = "2026-10-12", due = "2026-10-14"), today))
    }

    @Test fun theRowMetaCarriesThatReason() {
        val words = TasksLogic.meta(testWords(), task("a", priority = "high", start = "2026-10-21", due = "2026-12-06"), today, LocalDateTime.of(2026, 10, 2, 0, 0)).joinToString("") { it.text }
        assertEquals("High · due Dec 6 · starts today", words)
    }
}
