package example.hq.spike.ui.inbox

import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import example.hq.spike.ui.shell.LocalNeedsLayerOpen
import example.hq.spike.ui.theme.HqTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** Activity: the Updates | Done switch, what Done keeps, and the card that says what came in while the person was away. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w390dp-h1200dp-xxhdpi")
class ActivityPaneTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @org.junit.Before fun english() = java.util.Locale.setDefault(java.util.Locale.ENGLISH)

    private fun update(id: String, read: Boolean?, title: String = "Update $id") =
        InboxCard(id, CardKind.Update, title, "", "", "2026-10-21T08:00:00Z", CardIcon.Info, null, false, "", null, "", "info", read = read)

    private fun entry(id: String, expired: Boolean) = DoneEntry(id, "Entry $id", "2026-10-21T08:00:00Z", expired)

    private fun show(ui: InboxUi, actions: InboxActions = InboxActions(), layerOpen: Boolean = true, onSeeAllowed: () -> Unit = {}) {
        rule.setContent { HqTheme { CompositionLocalProvider(LocalNeedsLayerOpen provides layerOpen) { InboxScreen(ui, actions, onTakeLook = {}, onSeeAllowed = onSeeAllowed) } } }
    }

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

    // ---------------------------------------------------------------- the tabs and the switch

    @Test fun theLayerHasNeedsYouAndActivityWithTheUnreadCountOnActivity() {
        show(InboxUi(loaded = true, tab = InboxTab.Updates, updates = listOf(update("a", false), update("b", true), update("c", false))))
        rule.onNodeWithText("Needs you").assertIsDisplayed()
        rule.onNodeWithText("Activity").assertIsDisplayed()
        // Two of the three are unread: the count says 2 on Activity and on Updates under it, and never 3.
        assertEquals(2, rule.onAllNodesWithText("2").fetchSemanticsNodes().size)
        assertEquals(0, rule.onAllNodesWithText("3").fetchSemanticsNodes().size)
    }

    @Test fun theSwitchIsOnlyUnderActivity() {
        show(InboxUi(loaded = true, tab = InboxTab.Needs))
        assertEquals(0, rule.onAllNodesWithText("Done").fetchSemanticsNodes().size)
        assertEquals(0, rule.onAllNodesWithText("Updates").fetchSemanticsNodes().size)
    }

    @Test fun theSwitchChoosesBetweenUpdatesAndDone() {
        val chosen = mutableListOf<InboxTab>()
        show(InboxUi(loaded = true, tab = InboxTab.Updates), InboxActions(onTab = { chosen += it }))
        rule.onNodeWithText("Updates").assertIsSelected()
        rule.onNodeWithText("Done").performClick()
        assertEquals(listOf(InboxTab.Done), chosen)
    }

    @Test fun activityOpensOnUpdates() {
        val chosen = mutableListOf<InboxTab>()
        show(InboxUi(loaded = true, tab = InboxTab.Needs), InboxActions(onTab = { chosen += it }))
        rule.onNodeWithText("Activity").performClick()
        assertEquals(listOf(InboxTab.Updates), chosen)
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

    // ---------------------------------------------------------------- the card

    private fun showAway(ui: InboxUi, actions: InboxActions = InboxActions(), layerOpen: Boolean = false, onSeeAll: () -> Unit = {}) {
        rule.setContent { HqTheme { CompositionLocalProvider(LocalNeedsLayerOpen provides layerOpen) { AwayCard(ui, actions, onSeeAll) } } }
    }

    private val five = (1..5).map { update("u$it", false, "Event $it") }

    @Test fun theCardSaysHowManyAndSince() {
        showAway(InboxUi(loaded = true, updates = five))
        rule.onNodeWithText("While you were away").assertIsDisplayed()
        rule.onNodeWithText("5 updates since", substring = true).assertIsDisplayed()
        rule.onNodeWithText("Read").assertIsDisplayed()
    }

    @Test fun readOpensThreeRowsAndAnAndNMore() {
        showAway(InboxUi(loaded = true, updates = five))
        rule.onNodeWithText("Read").performClick()
        rule.onNodeWithText("Event 1").assertIsDisplayed()
        rule.onNodeWithText("Event 3").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithText("Event 4").fetchSemanticsNodes().size)
        rule.onNodeWithText("and 2 more").assertIsDisplayed()
        rule.onNodeWithText("See all in Activity").assertIsDisplayed()
    }

    @Test fun seeAllGoesToActivity() {
        var went = 0
        showAway(InboxUi(loaded = true, updates = five), onSeeAll = { went++ })
        rule.onNodeWithText("Read").performClick()
        rule.onNodeWithText("See all in Activity").performClick()
        assertEquals(1, went)
    }

    @Test fun markAllAsReadFromTheCardClosesIt() {
        var read = 0
        showAway(InboxUi(loaded = true, updates = five), InboxActions(onReadAll = { read++ }))
        rule.onNodeWithText("Read").performClick()
        rule.onNodeWithText("Mark all as read").performClick()
        assertEquals(1, read)
    }

    @Test fun theCardIsNotThereWhenNothingIsUnread() {
        showAway(InboxUi(loaded = true, updates = listOf(update("a", true))))
        assertEquals(0, rule.onAllNodesWithText("While you were away").fetchSemanticsNodes().size)
    }

    @Test fun theCardStaysAwayWhileNeedsYouIsOpen() {
        showAway(InboxUi(loaded = true, updates = five), layerOpen = true)
        assertEquals(0, rule.onAllNodesWithText("While you were away").fetchSemanticsNodes().size)
    }

    @Test fun fewerThanThreeUnreadHaveNoAndNMore() {
        showAway(InboxUi(loaded = true, updates = listOf(update("a", false, "Event a"), update("b", false, "Event b"))))
        rule.onNodeWithText("Read").performClick()
        rule.onNodeWithText("Event a").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithText("and 0 more", substring = true).fetchSemanticsNodes().size)
    }
}
