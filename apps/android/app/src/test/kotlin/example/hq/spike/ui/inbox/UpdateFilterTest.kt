package example.hq.spike.ui.inbox

import example.hq.spike.data.HqClient.AlertDialog
import example.hq.spike.data.HqClient.InboxItem
import example.hq.spike.testing.testWords
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** The chips above Updates: which one an update counts under, the counts, and what each chip shows. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class UpdateFilterTest {
    @Before fun english() = java.util.Locale.setDefault(java.util.Locale.ENGLISH)

    private fun card(id: String, link: String? = null, source: String? = null, kind: CardKind = CardKind.Update, fromHelper: Boolean = false) =
        InboxCard(id, kind, "Update $id", "", "", "2026-10-21T08:00:00Z", CardIcon.Info, null, false, "", link, "", "info", sourceTask = source, fromHelper = fromHelper)

    @Test fun aTaskReadyToCheckCountsUnderTasks() {
        assertEquals(UpdateFilter.Tasks, UpdateKinds.of(card("a", source = "task_ready_for_review")))
        assertEquals(UpdateFilter.Tasks, UpdateKinds.of(card("b", kind = CardKind.TaskReview)))
    }

    @Test fun aLinkToTasksCountsUnderTasks() {
        assertEquals(UpdateFilter.Tasks, UpdateKinds.of(card("a", link = "/tasks?task=FR-12")))
    }

    @Test fun aHelpersUpdateCountsUnderHelpers() {
        assertEquals(UpdateFilter.Helpers, UpdateKinds.of(card("a", source = "session-supervisor")))
        assertEquals(UpdateFilter.Helpers, UpdateKinds.of(card("b", link = "/helpers?session=s-1")))
        assertEquals(UpdateFilter.Helpers, UpdateKinds.of(card("c", fromHelper = true)))
        assertEquals(UpdateFilter.Helpers, UpdateKinds.of(card("d", kind = CardKind.HelperStuck)))
        assertEquals(UpdateFilter.Helpers, UpdateKinds.of(card("e", kind = CardKind.HelperAsks)))
    }

    @Test fun anythingUnclearIsHqsOwn() {
        assertEquals(UpdateFilter.Hq, UpdateKinds.of(card("a")))
        assertEquals(UpdateFilter.Hq, UpdateKinds.of(card("b", link = "/notes/Journal.md", source = "weekly-plan")))
        assertEquals(UpdateFilter.Hq, UpdateKinds.of(card("c", link = "https://example.com/tasks")))
    }

    @Test fun aTaskWinsOverAHelperWhenAnUpdateIsBoth() {
        assertEquals(UpdateFilter.Tasks, UpdateKinds.of(card("a", link = "/tasks", fromHelper = true)))
    }

    private val mixed = listOf(
        card("t1", source = "task_ready_for_review"), card("t2", link = "/tasks"), card("h1", source = "session-supervisor"),
        card("h2", fromHelper = true), card("q1"), card("q2"),
    )

    @Test fun theCountsAddUpAndAllIsEveryUpdate() {
        val counts = UpdateKinds.counts(mixed)
        assertEquals(mapOf(UpdateFilter.All to 6, UpdateFilter.Tasks to 2, UpdateFilter.Helpers to 2, UpdateFilter.Hq to 2), counts)
        assertEquals(counts.getValue(UpdateFilter.All), counts.getValue(UpdateFilter.Tasks) + counts.getValue(UpdateFilter.Helpers) + counts.getValue(UpdateFilter.Hq))
    }

    @Test fun noUpdatesCountsZeroEverywhere() {
        assertEquals(UpdateFilter.entries.associateWith { 0 }, UpdateKinds.counts(emptyList()))
    }

    @Test fun aChipShowsOnlyItsUpdatesInTheirOrder() {
        assertEquals(listOf("t1", "t2", "h1", "h2", "q1", "q2"), UpdateKinds.shown(mixed, UpdateFilter.All).map { it.id })
        assertEquals(listOf("t1", "t2"), UpdateKinds.shown(mixed, UpdateFilter.Tasks).map { it.id })
        assertEquals(listOf("h1", "h2"), UpdateKinds.shown(mixed, UpdateFilter.Helpers).map { it.id })
        assertEquals(listOf("q1", "q2"), UpdateKinds.shown(mixed, UpdateFilter.Hq).map { it.id })
    }

    @Test fun theChipsReadAsTheirNameAndCount() {
        val w = testWords()
        assertEquals(listOf("All 6", "Tasks 2", "Helpers 2", "HQ 2"), UpdateFilter.entries.map { it.label(w, 6.takeIf { n -> it == UpdateFilter.All } ?: 2) })
        assertEquals("HQ", UpdateFilter.Hq.word(w))
    }

    @Test fun aChipShowsOnlyWhileThereIsSomethingToChoose() {
        fun counts(tasks: Int, helpers: Int, hq: Int) = mapOf(UpdateFilter.All to tasks + helpers + hq, UpdateFilter.Tasks to tasks, UpdateFilter.Helpers to helpers, UpdateFilter.Hq to hq)
        assertEquals(listOf(UpdateFilter.All, UpdateFilter.Tasks, UpdateFilter.Hq), UpdateKinds.chips(counts(2, 0, 1), UpdateFilter.All))
        assertEquals("one kind is the whole list", emptyList<UpdateFilter>(), UpdateKinds.chips(counts(0, 0, 3), UpdateFilter.All))
        assertEquals(
            "a chip that was just emptied stays, so there is a way back to All",
            listOf(UpdateFilter.All, UpdateFilter.Tasks, UpdateFilter.Hq), UpdateKinds.chips(counts(0, 0, 3), UpdateFilter.Tasks),
        )
        assertEquals(listOf(UpdateFilter.All, UpdateFilter.Hq), UpdateKinds.chips(counts(0, 0, 3), UpdateFilter.Hq))
    }

    // ---------------------------------------------------------------- from what HQ sends

    private fun item(source: String?, link: String? = null, dialog: AlertDialog? = null) =
        InboxItem("u1", "fyi", "Something happened", "It did.", "pending", "2026-10-21T12:00:00+00:00", link, source, null, listOf("dismiss"), dialog = dialog)

    @Test fun theCardKeepsWhatWroteItAndWhetherAHelperAsked() {
        val dialog = AlertDialog("s-1", 1, "approval", "Run it?", null, "Yes", answered = false)
        val fromSource = InboxWords.card(item("session-supervisor"))
        assertEquals("session-supervisor", fromSource.sourceTask)
        assertFalse(fromSource.fromHelper)
        assertTrue(InboxWords.card(item(null, dialog = dialog)).fromHelper)
        assertNull(InboxWords.card(item(null)).sourceTask)
    }

    @Test fun anItemFromHqReachesTheChipItBelongsTo() {
        assertEquals(UpdateFilter.Helpers, UpdateKinds.of(InboxWords.card(item("session-supervisor"))))
        assertEquals(UpdateFilter.Tasks, UpdateKinds.of(InboxWords.card(item(null, link = "/tasks?task=FR-3"))))
        assertEquals(UpdateFilter.Hq, UpdateKinds.of(InboxWords.card(item("weekly-plan"))))
    }
}
