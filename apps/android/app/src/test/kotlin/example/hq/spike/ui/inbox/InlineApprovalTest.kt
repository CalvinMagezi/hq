package example.hq.spike.ui.inbox

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import example.hq.spike.data.HqClient
import example.hq.spike.data.summaryRows
import example.hq.spike.ui.theme.HqTheme
import org.json.JSONArray
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** A request HQ summarised is answered on its card in the chat, with Details one tap away and the answer left in place. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w390dp-h1200dp-xxhdpi")
class InlineApprovalTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @org.junit.Before fun english() = java.util.Locale.setDefault(java.util.Locale.ENGLISH)

    private val rows = listOf(HqClient.SummaryRow("Computer", "laptop"), HqClient.SummaryRow("Command", "\$ git push"))
    private val longDescription = "Your chat with HQ asks to run host_run with exactly these arguments:\n\n" + "{\"argv\": [\"x\"]}".repeat(60)

    private fun item(summary: List<HqClient.SummaryRow>) = HqClient.InboxItem(
        "val_1", "action_needed", "HQ wants to run a command on laptop", longDescription, "pending", "2026-12-01T12:00:00+00:00", null, null, null, listOf("approve", "reject"),
        approval = HqClient.ApprovalFacts("host_run", "{}", loses = false, verb = null, threadId = "th-1", summary = summary),
    )

    @Test fun summaryRowsSkipEmptyOnes() {
        val parsed = summaryRows(JSONArray("""[{"label":"Command","value":"${'$'} ls"},{"label":"","value":"x"},{"label":"Folder","value":"  "}]"""))
        assertEquals(listOf(HqClient.SummaryRow("Command", "\$ ls")), parsed)
        assertTrue(summaryRows(null).isEmpty())
    }

    @Test fun aLongRequestWithASummaryIsAnsweredOnItsCard() {
        val card = InboxWords.card(item(rows))
        assertTrue(card.canAllow)
        assertEquals(rows, card.summary)
    }

    private fun tainted(loses: Boolean) = item(rows).let { it.copy(approval = it.approval!!.copy(tainted = true, loses = loses)) }

    @Test fun afterOutsideTextTheCardWarnsAndAnswers() {
        val card = InboxWords.card(tainted(loses = false))
        assertTrue(card.canAllow)
        rule.setContent { HqTheme { ChatNeeds(listOf(card), InboxUi(loaded = true, needs = listOf(card)), InboxActions(), layerOpen = false) } }
        rule.onNodeWithText("Allow once").assertIsDisplayed()
        rule.onNodeWithText("This chat has read outside text", substring = true).assertIsDisplayed()
    }

    @Test fun afterOutsideTextACallThatLosesSomethingOpensItsDetailsFirst() {
        assertFalse(InboxWords.card(tainted(loses = true)).canAllow)
    }

    @Test fun aLongRequestWithNoSummaryStillOpensItsDetailsFirst() {
        // An older HQ sends no summary: the card cannot show the whole call, so it is not answered from the card.
        assertFalse(InboxWords.card(item(emptyList())).canAllow)
    }

    @Test fun aChatShowsItsWatchedHelpersAccessRequests() {
        val grant = InboxCard("g1", CardKind.SandboxGrant, "t", "b", "", "", CardIcon.Info, "s-1", true, "Allow", null, "", "pending", sandboxGrant = ParsedSandboxGrant("s-1", null, "o/r", "egress", "example.com", ""))
        assertEquals(listOf("g1"), needsOfChat(listOf(grant), "th-1", setOf("s-1")).map { it.id })
        assertTrue(needsOfChat(listOf(grant), "th-1", setOf("s-2")).isEmpty())
        assertTrue(needsOfChat(listOf(grant), "th-1").isEmpty())
    }

    @Test fun theCardShowsTheSummaryAllowDeclineAndDetails() {
        val card = InboxWords.card(item(rows))
        var allowed = 0
        var declined = 0
        var details = 0
        val actions = InboxActions(onAllow = { allowed++ }, onNotNow = { declined++ }, onDetails = { details++ })
        rule.setContent { HqTheme { ChatNeeds(listOf(card), InboxUi(loaded = true, needs = listOf(card)), actions, layerOpen = false) } }
        rule.onNodeWithText("\$ git push").assertIsDisplayed()
        rule.onNodeWithText("Allow once").performClick()
        rule.onNodeWithText("Decline").performClick()
        rule.onNodeWithText("Details").performClick()
        assertEquals(1, allowed)
        assertEquals(1, declined)
        assertEquals(1, details)
        assertEquals(0, rule.onAllNodesWithText("Open").fetchSemanticsNodes().size)
    }

    private val spawnRows = listOf(
        HqClient.SummaryRow("Helper", "claude-total"),
        HqClient.SummaryRow("Computer", "laptop"),
        HqClient.SummaryRow("Goal", "Fix the login test"),
        HqClient.SummaryRow("Mode", "builder · Drive on"),
    )
    private val spawnArgs = "{\"harness\":\"claude-total\",\"host\":\"laptop\"}"

    private fun spawn(summary: List<HqClient.SummaryRow>) = HqClient.InboxItem(
        "val_2", "action_needed", "HQ wants to start claude-total on laptop", "Your chat with HQ asks to run harness_session_spawn with exactly these arguments:\n\n$spawnArgs", "pending", "2026-12-01T12:00:00+00:00", null, null, null, listOf("approve", "reject"),
        approval = HqClient.ApprovalFacts("harness_session_spawn", spawnArgs, loses = false, verb = null, threadId = "th-1", summary = summary),
    )

    @Test fun aHelperStartDetailsLeadWithTheFactsAndHideTheRawCall() {
        val card = InboxWords.card(spawn(spawnRows))
        assertEquals(spawnRows, card.summary)
        rule.setContent { HqTheme { InboxDetails(card, null, offline = false, actions = InboxActions()) } }
        rule.onNodeWithText("claude-total").assertIsDisplayed()
        rule.onNodeWithText("Fix the login test").assertIsDisplayed()
        rule.onNodeWithText("builder · Drive on").assertIsDisplayed()
        rule.onNodeWithText("Show the exact request").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithText("harness_session_spawn").fetchSemanticsNodes().size)
        assertEquals(0, rule.onAllNodesWithText(spawnArgs).fetchSemanticsNodes().size)
        rule.onNodeWithText("Show the exact request").performClick()
        rule.onNodeWithText("harness_session_spawn").assertIsDisplayed()
        rule.onNodeWithText(spawnArgs).assertIsDisplayed()
    }

    @Test fun aRequestWithNoSummaryKeepsItsRawCallOpenOnItsDetails() {
        val card = InboxWords.card(spawn(emptyList()))
        rule.setContent { HqTheme { InboxDetails(card, null, offline = false, actions = InboxActions()) } }
        rule.onNodeWithText("harness_session_spawn").assertIsDisplayed()
        rule.onNodeWithText(spawnArgs).assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithText("Show the exact request").fetchSemanticsNodes().size)
    }

    @Test fun anAnsweredRequestLeavesItsAnswerInPlace() {
        val card = InboxWords.card(item(rows))
        val resolved = listOf(Resolved(card, allowed = false))
        assertEquals(resolved, resolvedOfChat(resolved, "th-1"))
        assertTrue(resolvedOfChat(resolved, "th-2").isEmpty())
        rule.setContent { HqTheme { ChatNeeds(emptyList(), InboxUi(loaded = true), InboxActions(), layerOpen = false, resolved = resolved) } }
        rule.onNodeWithText("Declined").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithText("Allow once").fetchSemanticsNodes().size)
    }

    @Test fun safetyACardWithNoSummaryAndNoTaintedInfoNeverShowsInlineAllow() {
        val shortNoTaint = HqClient.InboxItem(
            "val_plain", "action_needed", "Allow HQ to open PRs for owner/demo?", "Short body.", "pending", "2026-12-13T10:00:00+00:00",
            null, "session-publish", "action_needed", listOf("approve", "reject"),
            approval = null, chat = null, hasChat = true,
        )
        val card = InboxWords.card(shortNoTaint)
        assertFalse(card.canAllow)
        rule.setContent { HqTheme { ChatNeeds(emptyList(), InboxUi(loaded = true, needs = listOf(card)), InboxActions(), layerOpen = false, otherCards = listOf(card)) } }
        rule.onNodeWithText("Not from this chat").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithText("Allow once").fetchSemanticsNodes().size)
    }

    @Test fun needsOfChatMatchesByServerChatAndOtherNeedsCapsAtThree() {
        val dlg = InboxCard("d1", CardKind.HelperAsks, "Helper", "Run?", "", "", CardIcon.Sparkle, "hs-1", true, "Allow once", null, "", "pending", chat = "th-1", hasChat = true)
        val cmd = InboxCard("c1", CardKind.Approval, "Cmd", "b", "", "", CardIcon.Info, null, false, "Allow", null, "", "pending", chat = "th-1", hasChat = true)
        val others = (1..5).map { i -> InboxCard("o$i", CardKind.Approval, "Other $i", "b", "", "", CardIcon.Info, null, false, "Allow", null, "", "pending", chat = null, hasChat = true) }
        val all = listOf(dlg, cmd) + others
        assertEquals(listOf("d1", "c1"), needsOfChat(all, "th-1").map { it.id })
        assertEquals(listOf("o1", "o2", "o3"), otherNeedsOfChat(all).map { it.id })
    }

    @Test fun taintedCardShowsReviewedSafeButton() {
        val card = InboxWords.card(tainted(loses = false))
        var reviewed: Pair<String, String>? = null
        rule.setContent {
            HqTheme {
                ChatNeeds(
                    listOf(card),
                    InboxUi(loaded = true, needs = listOf(card)),
                    InboxActions(),
                    layerOpen = false,
                    threadId = "th-1",
                    through = "msg-9",
                    onMarkReviewed = { tid, through -> reviewed = tid to through },
                )
            }
        }
        rule.onNodeWithText("I checked this, it's safe").assertIsDisplayed().performClick()
        rule.waitForIdle()
        assertEquals("th-1" to "msg-9", reviewed)
    }

    @Test fun taintedCardHidesReviewedSafeButtonWhileStreaming() {
        val card = InboxWords.card(tainted(loses = false))
        rule.setContent {
            HqTheme {
                ChatNeeds(
                    listOf(card),
                    InboxUi(loaded = true, needs = listOf(card)),
                    InboxActions(),
                    layerOpen = false,
                    threadId = "th-1",
                    through = "msg-9",
                    streaming = true,
                    onMarkReviewed = { _, _ -> },
                )
            }
        }
        assertEquals(0, rule.onAllNodesWithText("I checked this, it's safe").fetchSemanticsNodes().size)
    }

    @Test fun reviewedSafeButtonOn409RefreshesThreadAndSaysChatChanged() {
        val card = InboxWords.card(tainted(loses = false))
        var refreshes = 0
        rule.setContent {
            HqTheme {
                ChatNeeds(
                    listOf(card),
                    InboxUi(loaded = true, needs = listOf(card)),
                    InboxActions(),
                    layerOpen = false,
                    threadId = "th-1",
                    through = "msg-old",
                    onMarkReviewed = { _, _ -> throw example.hq.spike.data.HqUnavailable("conflict", status = HqClient.HTTP_CONFLICT) },
                    onRefreshThread = { refreshes++ },
                )
            }
        }
        rule.onNodeWithText("I checked this, it's safe").assertIsDisplayed().performClick()
        rule.waitForIdle()
        assertEquals(1, refreshes)
        rule.onNodeWithText("The chat changed, check again.").assertIsDisplayed()
        rule.onNodeWithText("I checked this, it's safe").assertIsDisplayed()
    }
}
