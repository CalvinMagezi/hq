package example.hq.spike.ui.inbox

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import example.hq.spike.ui.theme.HqTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** The Inbox: its first screen (what needs the owner, what happened while they were away) and its history, Updates and Done. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w390dp-h1200dp-xxhdpi")
class ActivityPaneTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @org.junit.Before fun english() = java.util.Locale.setDefault(java.util.Locale.ENGLISH)

    private fun update(id: String, read: Boolean?, title: String = "Update $id") =
        InboxCard(id, CardKind.Update, title, "", "", "2026-10-21T08:00:00Z", CardIcon.Info, null, false, "", null, "", "info", read = read)

    private fun entry(id: String, expired: Boolean) = DoneEntry(id, "Entry $id", "2026-10-21T08:00:00Z", expired)

    private fun show(ui: InboxUi, actions: InboxActions = InboxActions(), onSeeAllowed: () -> Unit = {}) {
        rule.setContent { HqTheme { InboxScreen(ui, actions, onTakeLook = {}, onSeeAllowed = onSeeAllowed) } }
    }

    private fun count(text: String) = rule.onAllNodesWithText(text).fetchSemanticsNodes().size

    @Test fun doneLinksToEverythingThePersonAllowed() {
        var opened = 0
        show(InboxUi(loaded = true, tab = InboxTab.Done, done = listOf(entry("a", false))), onSeeAllowed = { opened++ })
        rule.onNodeWithText("See everything you allowed").performClick()
        assertEquals(1, opened)
    }

    private fun assertSaysHqDidNotAnswer(tab: InboxTab) {
        var asked = 0
        show(InboxUi(loaded = true, offline = true, tab = tab), InboxActions(onRefresh = { asked++ }))
        rule.onNodeWithText("HQ has not answered yet, so this list cannot be shown.").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithText("No updates.").fetchSemanticsNodes().size)
        assertEquals(0, rule.onAllNodesWithText("Nothing decided yet.").fetchSemanticsNodes().size)
        rule.onNodeWithText("Try again").performClick()
        assertEquals(1, asked)
    }

    @Test fun updatesSaysHqDidNotAnswerInsteadOfNoUpdates() = assertSaysHqDidNotAnswer(InboxTab.Updates)

    @Test fun doneSaysHqDidNotAnswerInsteadOfNothingDecided() = assertSaysHqDidNotAnswer(InboxTab.Done)

    @Test fun theUpdatesPaneHasNoAccessLink() {
        show(InboxUi(loaded = true, tab = InboxTab.Updates))
        assertEquals(0, rule.onAllNodesWithText("See everything you allowed").fetchSemanticsNodes().size)
    }

    // ---------------------------------------------------------------- the history

    @Test fun theSwitchChoosesBetweenUpdatesAndDone() {
        val chosen = mutableListOf<InboxTab>()
        show(InboxUi(loaded = true, tab = InboxTab.Updates), InboxActions(onTab = { chosen += it }))
        rule.onNodeWithText("Updates").assertIsSelected()
        rule.onNodeWithText("Done").performClick()
        rule.onNodeWithText("Earlier and history").performClick()
        assertEquals(listOf(InboxTab.Done, InboxTab.Needs), chosen)
    }

    @Test fun whatWaitsWithoutAskingIsFoldedInTheHistoryWithNoCount() {
        val quiet = InboxCard("q", CardKind.Approval, "A held change", "b", "", "", CardIcon.Info, null, false, "Allow", null, "", "pending", section = "quiet")
        show(InboxUi(loaded = true, tab = InboxTab.Updates, sectioned = true, needs = listOf(quiet)))
        rule.onNodeWithText("Also waiting").assertIsDisplayed()
        assertEquals(0, count("A held change"))
        rule.onNodeWithText("Open").performClick()
        rule.onNodeWithText("A held change").assertIsDisplayed()
    }

    // ---------------------------------------------------------------- updates

    @Test fun anUnreadUpdateHasADotAndAReadOneDoesNot() {
        show(InboxUi(loaded = true, tab = InboxTab.Updates, updates = listOf(update("a", false), update("b", true))))
        assertEquals(1, rule.onAllNodesWithTag("unread-dot").fetchSemanticsNodes().size)
    }

    @Test fun markAllAsReadIsOfferedOnlyWhileSomethingIsUnread() {
        var read = 0
        show(InboxUi(loaded = true, tab = InboxTab.Updates, updates = listOf(update("a", false))), InboxActions(onReadAll = { read++ }))
        rule.onNodeWithText("Mark all as read").performClick()
        assertEquals(1, read)
    }

    @Test fun withEverythingReadThereIsNothingToMark() {
        show(InboxUi(loaded = true, tab = InboxTab.Updates, updates = listOf(update("a", true))))
        assertEquals(0, rule.onAllNodesWithText("Mark all as read").fetchSemanticsNodes().size)
    }

    // ---------------------------------------------------------------- done

    @Test fun doneListsWhatWasDecidedByDay() {
        show(InboxUi(loaded = true, tab = InboxTab.Done, done = listOf(entry("a", false), entry("b", false))))
        rule.onNodeWithText("Entry a").assertIsDisplayed()
        rule.onNodeWithText("Entry b").assertIsDisplayed()
        rule.onNodeWithText("Clear this list").assertIsDisplayed()
    }

    @Test fun anEmptyDoneSaysSoAndOffersNothingToClear() {
        show(InboxUi(loaded = true, tab = InboxTab.Done))
        rule.onNodeWithText("Nothing decided yet.").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithText("Clear this list").fetchSemanticsNodes().size)
    }

    @Test fun clearThisListAsksHqToEmptyIt() {
        var cleared = 0
        show(InboxUi(loaded = true, tab = InboxTab.Done, done = listOf(entry("a", false))), InboxActions(onClearDone = { cleared++ }))
        rule.onNodeWithText("Clear this list").performClick()
        assertEquals(1, cleared)
    }

    @Test fun theSitesHqReadsWithoutAskingEachHaveARemove() {
        val removed = mutableListOf<String>()
        show(InboxUi(loaded = true, tab = InboxTab.Done, sites = listOf("docs.example.com", "news.example.org")), InboxActions(onForgetSite = { removed += it }))
        rule.onNodeWithText("docs.example.com").assertIsDisplayed()
        rule.onNodeWithText("news.example.org").assertIsDisplayed()
        rule.onAllNodesWithText("Remove")[1].performClick()
        assertEquals(listOf("news.example.org"), removed)
    }

    @Test fun noSitesMeansNoSection() {
        show(InboxUi(loaded = true, tab = InboxTab.Done, done = listOf(entry("a", false))))
        assertEquals(0, rule.onAllNodesWithText("Remove").fetchSemanticsNodes().size)
    }

    @Test fun requestsHqStoppedWaitingOnAreFoldedUntilOpened() {
        val restored = mutableListOf<String>()
        var all = 0
        show(
            InboxUi(loaded = true, tab = InboxTab.Done, done = listOf(entry("a", false), entry("g1", true), entry("g2", true))),
            InboxActions(onRestore = { restored += it.id }, onRestoreAll = { all++ }),
        )
        rule.onNodeWithText("No longer waiting · 2").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithText("Restore").fetchSemanticsNodes().size)
        rule.onNodeWithText("No longer waiting · 2").performClick()
        rule.onAllNodesWithText("Restore")[0].performClick()
        assertEquals(listOf("g1"), restored)
        rule.onNodeWithText("Restore all 2").performClick()
        assertEquals(1, all)
    }

    @Test fun oneRequestThatIsNoLongerWaitingHasNoRestoreAll() {
        show(InboxUi(loaded = true, tab = InboxTab.Done, done = listOf(entry("g1", true))))
        rule.onNodeWithText("No longer waiting · 1").performClick()
        assertEquals(0, rule.onAllNodesWithText("Restore all 1").fetchSemanticsNodes().size)
        rule.onNodeWithText("Restore").assertIsDisplayed()
    }

    // ---------------------------------------------------------------- the first screen

    private fun ask(id: String, kind: CardKind = CardKind.Approval, section: String? = "needs") =
        InboxCard(id, kind, "Request $id", "b", "", "2026-10-21T08:00:00Z", CardIcon.Info, null, true, "Allow", null, "", "pending", section = section)

    private fun result(id: String, title: String = "Result $id") = update(id, false, title).copy(section = "away")

    @Test fun nothingWaitingSaysSoAndKeepsTheWayToTheHistory() {
        val chosen = mutableListOf<InboxTab>()
        show(InboxUi(loaded = true, sectioned = true), InboxActions(onTab = { chosen += it }))
        rule.onNodeWithText("Nothing needs you").assertIsDisplayed()
        assertEquals(0, count("While you were away"))
        rule.onNodeWithText("Earlier and history").performClick()
        assertEquals(listOf(InboxTab.Updates), chosen)
    }

    @Test fun finishedWorkWaitingForACheckIsNeverAskedForHere() {
        show(InboxUi(loaded = true, sectioned = true, needs = listOf(ask("review", CardKind.TaskReview, section = null))))
        rule.onNodeWithText("Nothing needs you").assertIsDisplayed()
        assertEquals(0, count("Request review"))
    }

    @Test fun twoCardsShowWholeAndTheRestFold() {
        show(InboxUi(loaded = true, sectioned = true, needs = (1..5).map { ask("a$it") }))
        assertEquals(1, count("Request a2"))
        assertEquals(0, count("Request a3"))
        rule.onNodeWithText("3 more waiting for you").performClick()
        assertEquals(1, count("Request a3"))
    }

    @Test fun whileYouWereAwayHoldsFiveLinesAndSaysSinceWhen() {
        show(InboxUi(loaded = true, sectioned = true, updates = (1..7).map { result("u$it") }))
        rule.onNodeWithText("While you were away").assertIsDisplayed()
        rule.onNodeWithText("since", substring = true).assertIsDisplayed()
        rule.onNodeWithText("Result u5").assertIsDisplayed()
        assertEquals(0, count("Result u6"))
        assertEquals(0, count("Mark all as read"))
    }

    @Test fun anUpdateHqDidNotPickIsLeftToTheHistory() {
        show(InboxUi(loaded = true, sectioned = true, updates = listOf(update("tip", false, "Skills improved"))))
        assertEquals(0, count("Skills improved"))
        assertEquals(0, count("While you were away"))
    }

    @Test fun anOlderHqShowsWhatIsUnread() {
        show(InboxUi(loaded = true, updates = listOf(update("a", false, "Unread one"), update("b", true, "Read one"))))
        rule.onNodeWithText("Unread one").assertIsDisplayed()
        assertEquals(0, count("Read one"))
    }

    @Test fun leavingMarksTheAwayLinesSeen() {
        val seen = mutableListOf<String>()
        val here = androidx.compose.runtime.mutableStateOf(true)
        rule.setContent { HqTheme { if (here.value) InboxScreen(InboxUi(loaded = true, sectioned = true, updates = listOf(result("u1"))), InboxActions(onRead = { seen += it.id }), onTakeLook = {}) } }
        rule.waitForIdle()
        assertEquals(emptyList<String>(), seen)
        here.value = false
        rule.waitForIdle()
        assertEquals(listOf("u1"), seen)
    }
}
