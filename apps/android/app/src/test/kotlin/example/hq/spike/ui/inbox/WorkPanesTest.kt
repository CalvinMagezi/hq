package example.hq.spike.ui.inbox

import androidx.activity.ComponentActivity
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import example.hq.spike.data.HqClient.TaskItem
import example.hq.spike.data.WatchedSession
import example.hq.spike.testing.testWords
import example.hq.spike.ui.chat.ChatActions
import example.hq.spike.ui.chat.SessionsUi
import example.hq.spike.ui.tasks.TasksUi
import example.hq.spike.ui.theme.HqTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** The Tasks and Helpers panes in the Needs-you sheet, the four-tab strip they need, and the chips over Updates. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w390dp-h1200dp-xxhdpi")
class WorkPanesTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @org.junit.Before fun english() = java.util.Locale.setDefault(java.util.Locale.ENGLISH)

    private fun task(id: String, status: String = "to_do", priority: String? = null, parent: String? = null, archived: String? = null, title: String = "Task $id") =
        TaskItem(id, "T-$id", title, "", status, priority, null, null, emptyList(), emptyList(), parent, 0, 0, null, null, "2026-10-01 10:00:00", archivedAt = archived)

    private fun session(id: String, label: String, status: String = "working") =
        WatchedSession(id, label, "claude-code", status, true, false, "T-1")

    private val doors = WorkDoors(onTasks = {}, onHelpers = {})

    // ---------------------------------------------------------------- what the Tasks pane lists

    @Test fun theTasksThatNeedYouComeFirstThenWhatIsGoingThenWhatWaits() {
        val tasks = listOf(task("a", "to_do"), task("b", "in_progress"), task("c", "ready_for_review"), task("d", "blocked"))
        assertEquals(listOf("d", "c", "b", "a"), WorkPaneWords.openTasks(tasks).map { it.id })
    }

    @Test fun withinAStatusTheMostUrgentIsFirst() {
        val tasks = listOf(task("a", "in_progress", priority = "low"), task("b", "in_progress", priority = "urgent"), task("c", "in_progress", priority = "high"))
        assertEquals(listOf("b", "c", "a"), WorkPaneWords.openTasks(tasks).map { it.id })
    }

    @Test fun doneSubtaskAndPutAwayTasksAreLeftOut() {
        val tasks = listOf(task("a", "complete"), task("b", parent = "z"), task("c", archived = "2026-10-02 10:00:00"), task("d", "in_progress"))
        assertEquals(listOf("d"), WorkPaneWords.openTasks(tasks).map { it.id })
    }

    @Test fun onlyAStuckOrReadyTaskIsHeldUpByYou() {
        assertTrue(WorkPaneWords.needsOwner(task("a", "blocked")))
        assertTrue(WorkPaneWords.needsOwner(task("b", "ready_for_review")))
        assertEquals(listOf(false, false), listOf("in_progress", "to_do").map { WorkPaneWords.needsOwner(task("c", it)) })
    }

    @Test fun aRowSaysWhereTheTaskStandsInTheTasksScreensWords() {
        val w = testWords()
        assertEquals(listOf("Stuck", "Ready to check", "In progress", "To do"), listOf("blocked", "ready_for_review", "in_progress", "to_do").map { WorkPaneWords.status(w, task("a", it)) })
    }

    // ---------------------------------------------------------------- the Tasks pane on screen

    private fun showTasks(ui: TasksUi, onOpen: (TaskItem) -> Unit = {}, doors: WorkDoors = this.doors) {
        rule.setContent { HqTheme { TasksPane(ui, onOpen, doors) } }
    }

    @Test fun theTasksPaneListsTheOpenTasksWithTheirStatus() {
        showTasks(TasksUi(loaded = true, tasks = listOf(task("a", "in_progress", title = "Order tracker, May"), task("b", "blocked", title = "Loan plan"), task("c", "complete", title = "Done already"))))
        assertEquals(2, rule.onAllNodesWithTag("task-row").fetchSemanticsNodes().size)
        rule.onNodeWithText("Order tracker, May").assertIsDisplayed()
        rule.onNodeWithText("In progress").assertIsDisplayed()
        rule.onNodeWithText("Stuck").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithText("Done already").fetchSemanticsNodes().size)
    }

    @Test fun aTaskOpensItsPageWhenTapped() {
        val opened = mutableListOf<String>()
        showTasks(TasksUi(loaded = true, tasks = listOf(task("a", "in_progress", title = "Order tracker, May"))), onOpen = { opened += it.id })
        rule.onNodeWithText("Order tracker, May").performClick()
        assertEquals(listOf("a"), opened)
    }

    @Test fun whenHqDidNotAnswerAndNothingWasReadThePaneSaysThatNotThatNothingIsOpen() {
        var asked = 0
        rule.setContent { HqTheme { TasksPane(TasksUi(loaded = true, offline = true), {}, doors, onTryAgain = { asked++ }) } }
        rule.onNodeWithText("HQ has not answered yet, so your tasks cannot be shown.").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithText("Nothing in progress. Tasks HQ is working on show here.").fetchSemanticsNodes().size)
        rule.onNodeWithText("Try again").performClick()
        assertEquals(1, asked)
    }

    @Test fun anAnswerLostAfterTasksWereReadKeepsTheLastListAndSaysNothingElse() {
        showTasks(TasksUi(loaded = true, offline = true, tasks = listOf(task("a", "in_progress", title = "Order tracker, May"))))
        rule.onNodeWithText("Order tracker, May").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithText("HQ has not answered yet, so your tasks cannot be shown.").fetchSemanticsNodes().size)
    }

    @Test fun withNothingOpenThePaneSaysSo() {
        showTasks(TasksUi(loaded = true, tasks = listOf(task("a", "complete"))))
        rule.onNodeWithText("Nothing in progress. Tasks HQ is working on show here.").assertIsDisplayed()
    }

    @Test fun beforeTheTasksHaveLoadedThePaneDoesNotClaimThereAreNone() {
        showTasks(TasksUi(loaded = false))
        assertEquals(0, rule.onAllNodesWithText("Nothing in progress. Tasks HQ is working on show here.").fetchSemanticsNodes().size)
    }

    @Test fun bothPanesEndWithTheWayToTheWholeScreens() {
        var tasks = 0
        var helpers = 0
        showTasks(TasksUi(loaded = true), doors = WorkDoors(onTasks = { tasks++ }, onHelpers = { helpers++ }))
        rule.onNodeWithText("Where HQ and its helpers work").assertIsDisplayed()
        rule.onNodeWithText("Tasks").performClick()
        rule.onNodeWithText("Helpers").performClick()
        assertEquals(1, tasks)
        assertEquals(1, helpers)
    }

    // ---------------------------------------------------------------- the Helpers pane

    private fun showHelpers(sessions: SessionsUi, actions: ChatActions = ChatActions(), doors: WorkDoors = this.doors) {
        rule.setContent { HqTheme { HelpersPane(sessions, actions, doors) } }
    }

    @Test fun theHelpersPaneListsTheAgentsThisChatWatchesWithNoDriveSwitch() {
        showHelpers(SessionsUi(sessions = listOf(session("s1", "Fix the tests"), session("s2", "Sort the receipts"))))
        rule.onNodeWithText("AGENTS IN THIS CHAT").assertIsDisplayed()
        rule.onNodeWithText("Fix the tests").assertIsDisplayed()
        rule.onNodeWithText("Sort the receipts").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithText("Let HQ drive").fetchSemanticsNodes().size)
    }

    @Test fun withNoAgentsTheHelpersPaneSaysSoAndKeepsTheDoors() {
        showHelpers(SessionsUi())
        rule.onNodeWithText("This chat isn't watching any agents.").assertIsDisplayed()
        rule.onNodeWithText("Helpers").assertIsDisplayed()
    }

    @Test fun showingTheHelpersPaneReadsTheAgentsOnce() {
        var reads = 0
        showHelpers(SessionsUi(), ChatActions(onRefreshSessions = { reads++ }))
        rule.waitForIdle()
        assertEquals(1, reads)
    }

    // ---------------------------------------------------------------- the four tabs and the chips, in the sheet

    private fun update(id: String, source: String? = null, read: Boolean? = false) =
        InboxCard(id, CardKind.Update, "Update $id", "", "", "2026-10-21T08:00:00Z", CardIcon.Info, null, false, "", null, "", "info", read = read, sourceTask = source)

    private fun sheet(ui: InboxUi, actions: InboxActions = InboxActions(), work: Boolean = true) {
        val tasksPane: (@androidx.compose.runtime.Composable () -> Unit)? =
            if (work) { { TasksPane(TasksUi(loaded = true, tasks = listOf(task("a", "in_progress", title = "Order tracker, May"))), {}, doors) } } else null
        val helpersPane: (@androidx.compose.runtime.Composable () -> Unit)? =
            if (work) { { HelpersPane(SessionsUi(sessions = listOf(session("s1", "Fix the tests"))), ChatActions(), doors) } } else null
        rule.setContent { HqTheme { InboxScreen(ui, actions, onTakeLook = {}, tasksPane = tasksPane, helpersPane = helpersPane) } }
    }

    /** A tab of the strip: the doors at the foot of a pane say "Tasks" too, but only a tab can be selected. */
    private fun tab(name: String) = rule.onNode(hasText(name) and isSelectable())

    @Test fun theSheetHasFourTabsWhenTheShellGivesItThePanes() {
        sheet(InboxUi(loaded = true, tab = InboxTab.Needs))
        for (name in listOf("Needs you", "Activity", "Tasks", "Helpers")) tab(name).assertIsDisplayed()
    }

    @Test @Config(sdk = [35], qualifiers = "w360dp-h800dp-xxhdpi", fontScale = 1.6f)
    fun atLargeTextTheLastTabCanStillBeReached() {
        val chosen = mutableListOf<InboxTab>()
        sheet(InboxUi(loaded = true, tab = InboxTab.Needs), InboxActions(onTab = { chosen += it }))
        tab("Helpers").performScrollTo().assertIsDisplayed().performClick()
        assertEquals(listOf(InboxTab.Helpers), chosen)
    }

    @Test fun withoutThePanesTheSheetKeepsItsTwoTabs() {
        sheet(InboxUi(loaded = true, tab = InboxTab.Needs), work = false)
        assertEquals(0, rule.onAllNodesWithText("Tasks").fetchSemanticsNodes().size)
        assertEquals(0, rule.onAllNodesWithText("Helpers").fetchSemanticsNodes().size)
    }

    @Test fun tappingTasksOrHelpersAsksForThatTab() {
        val chosen = mutableListOf<InboxTab>()
        sheet(InboxUi(loaded = true, tab = InboxTab.Needs), InboxActions(onTab = { chosen += it }))
        tab("Tasks").performClick()
        tab("Helpers").performClick()
        assertEquals(listOf(InboxTab.Tasks, InboxTab.Helpers), chosen)
    }

    @Test fun theTabYouAreOnIsTheSelectedOne() {
        sheet(InboxUi(loaded = true, tab = InboxTab.Tasks))
        tab("Tasks").assertIsSelected()
        rule.onNodeWithText("Order tracker, May").assertIsDisplayed()
    }

    @Test fun theHelpersTabShowsTheHelpersPane() {
        sheet(InboxUi(loaded = true, tab = InboxTab.Helpers))
        tab("Helpers").assertIsSelected()
        rule.onNodeWithText("Fix the tests").assertIsDisplayed()
    }

    @Test fun activityStaysSelectedOnBothOfItsViews() {
        sheet(InboxUi(loaded = true, tab = InboxTab.Done))
        tab("Activity").assertIsSelected()
    }

    @Test fun theTasksAndHelpersTabsHaveNoUpdatesSwitchOrChips() {
        sheet(InboxUi(loaded = true, tab = InboxTab.Tasks))
        assertEquals(0, rule.onAllNodesWithText("Updates").fetchSemanticsNodes().size)
        assertEquals(0, rule.onAllNodesWithTag("update-chips").fetchSemanticsNodes().size)
    }

    private val updates = listOf(update("t1", "task_ready_for_review"), update("h1", "session-supervisor"), update("h2", "session-supervisor"), update("q1"), update("q2"), update("q3"))

    @Test fun theChipsSitAboveTheUpdatesWithTheirCounts() {
        sheet(InboxUi(loaded = true, tab = InboxTab.Updates, updates = updates))
        for (chip in listOf("All 6", "Tasks 1", "Helpers 2", "HQ 3")) rule.onNodeWithText(chip).assertIsDisplayed()
        rule.onNodeWithText("All 6").assertIsSelected()
    }

    @Test fun aChipNarrowsTheListToWhatItCounts() {
        sheet(InboxUi(loaded = true, tab = InboxTab.Updates, updates = updates))
        rule.onNodeWithText("Helpers 2").performClick()
        rule.onNodeWithText("Helpers 2").assertIsSelected()
        rule.onNodeWithText("Update h1").assertIsDisplayed()
        rule.onNodeWithText("Update h2").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithText("Update q1").fetchSemanticsNodes().size)
        assertEquals(0, rule.onAllNodesWithText("Update t1").fetchSemanticsNodes().size)
        rule.onNodeWithText("All 6").performClick()
        rule.onNodeWithText("Update q1").assertIsDisplayed()
    }

    @Test fun aChipEmptiedWhileItIsOnSaysThereAreNoUpdates() {
        var ui by mutableStateOf(InboxUi(loaded = true, tab = InboxTab.Updates, updates = listOf(update("t1", "task_ready_for_review"), update("q1"))))
        rule.setContent { HqTheme { InboxScreen(ui, InboxActions(), onTakeLook = {}) } }
        rule.onNodeWithText("Tasks 1").performClick()
        ui = ui.copy(updates = listOf(update("q1")))
        rule.onNodeWithText("Tasks 0").assertIsSelected()
        rule.onNodeWithText("No updates.").assertIsDisplayed()
        // Marking all read and clearing all still reach every update, so they stay.
        rule.onNodeWithText("Clear all updates").assertIsDisplayed()
    }

    @Test fun theChipsAreOnlyOnTheUpdatesView() {
        sheet(InboxUi(loaded = true, tab = InboxTab.Done, updates = updates))
        assertEquals(0, rule.onAllNodesWithTag("update-chips").fetchSemanticsNodes().size)
    }

    @Test fun noChipsOnNeedsYouEither() {
        sheet(InboxUi(loaded = true, tab = InboxTab.Needs, updates = updates))
        assertEquals(0, rule.onAllNodesWithTag("update-chips").fetchSemanticsNodes().size)
    }
}
