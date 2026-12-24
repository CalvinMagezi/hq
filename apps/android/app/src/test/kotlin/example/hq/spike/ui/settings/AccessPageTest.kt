package example.hq.spike.ui.settings

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import example.hq.spike.data.SandboxGrant
import example.hq.spike.data.SandboxGrantsSummary
import example.hq.spike.data.SandboxSummaryResponse
import example.hq.spike.ui.theme.HqTheme
import java.time.Instant
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** The Access page: three tiles, the intro, the sites HQ reads without asking, rules, what is allowed now, and history. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w390dp-h1600dp-xxhdpi")
class AccessPageTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @org.junit.Before fun english() = java.util.Locale.setDefault(java.util.Locale.ENGLISH)

    private val now = Instant.parse("2026-10-21T12:00:00Z")

    private fun grant(
        id: String, state: String = "active", capability: String = "fs_write", resource: String = "~/Documents/quotes", scope: String = "session",
        session: String = "s1", repo: String = "", decidedAt: Long = now.epochSecond - 3600,
    ) = SandboxGrant(id, session, null, "", repo, capability, resource, state, "owner", "", "", 0L, decidedAt, null, null, null, scope)

    private val data = AccessData(
        summary = SandboxSummaryResponse(7, SandboxGrantsSummary(approvedByPolicy = 12, approvedByOwner = 0, askedOwner = 4, declined = 0, refused = 1, standingRules = 2)),
        rules = listOf(grant("r1", capability = "egress", resource = "registry.example.com", scope = "repo", session = "repo:example/shop", repo = "example/shop", decidedAt = now.epochSecond - 3 * 86400)),
        grants = listOf(grant("g1"), grant("g2", state = "revoked", resource = "/tmp/old", decidedAt = now.epochSecond - 86400)),
        loaded = true,
    )

    private fun show(
        d: AccessData = data, sites: List<String> = emptyList(), revoking: String? = null, onRevoke: (String) -> Unit = {}, onForget: (String) -> Unit = {},
        revokeFailed: Boolean = false, onRetry: () -> Unit = {},
    ) {
        rule.setContent { HqTheme { AccessContent(d, sites, revoking, revokeFailed, onRevoke, onForget, onRetry, now) } }
    }

    @Test fun threeTilesCarryTheWeeksNumbers() {
        show()
        rule.onNodeWithText("12").assertIsDisplayed()
        rule.onNodeWithText("Allowed for you").assertIsDisplayed()
        rule.onNodeWithText("4").assertIsDisplayed()
        rule.onNodeWithText("Asked you").assertIsDisplayed()
        rule.onNodeWithText("1").assertIsDisplayed()
        rule.onNodeWithText("Refused").assertIsDisplayed()
        assertEquals(3, rule.onAllNodesWithText("In the last 7 days").fetchSemanticsNodes().size)
    }

    @Test fun theIntroFollowsTheTiles() {
        show()
        rule.onNodeWithText("What HQ and its helpers may do without asking you. Take any of it back and HQ asks again. A helper already at work keeps it until its turn ends or it is restarted.").assertIsDisplayed()
    }

    @Test fun noAnswerYetMeansNoTiles() {
        show(AccessData(loaded = false))
        assertEquals(0, rule.onAllNodesWithText("Allowed for you").fetchSemanticsNodes().size)
        assertEquals(3, rule.onAllNodesWithText("Loading access...").fetchSemanticsNodes().size)
        assertEquals(0, rule.onAllNodesWithText("No standing rules yet.").fetchSemanticsNodes().size)
    }

    @Test fun aListHqCouldNotGiveIsNeverCalledEmpty() {
        show(AccessData(rules = null, grants = emptyList(), loaded = true, failed = true))
        rule.onNodeWithText("Not known. HQ could not say.").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithText("No standing rules yet.").fetchSemanticsNodes().size)
        rule.onNodeWithText("No active grants right now.").assertIsDisplayed()
    }

    @Test fun aFailedReadSaysSoAndOffersToTryAgain() {
        var again = 0
        show(AccessData(loaded = true, failed = true), onRetry = { again++ })
        rule.onNodeWithText("Couldn't load access grants.").assertIsDisplayed()
        rule.onNodeWithText("Try again").performClick()
        assertEquals(1, again)
    }

    @Test fun sitesHqReadsWithoutAskingAreHereWithRemove() {
        val forgotten = mutableListOf<String>()
        show(sites = listOf("docs.example.com", "news.example.org"), onForget = { forgotten += it })
        rule.onNodeWithText("SITES HQ READS WITHOUT ASKING").performScrollTo().assertIsDisplayed()
        rule.onNodeWithText("docs.example.com").performScrollTo().assertIsDisplayed()
        rule.onAllNodesWithText("Remove")[0].performScrollTo().performClick()
        assertEquals(listOf("docs.example.com"), forgotten)
    }

    @Test fun withNoSitesThereIsNoSection() {
        show()
        assertEquals(0, rule.onAllNodesWithText("SITES HQ READS WITHOUT ASKING").fetchSemanticsNodes().size)
    }

    @Test fun aStandingRuleHasItsSentenceItsAgeAndRevoke() {
        val revoked = mutableListOf<String>()
        show(onRevoke = { revoked += it })
        rule.onNodeWithText("Every helper in example/shop may reach registry.example.com").assertIsDisplayed()
        rule.onNodeWithText("Allowed once and for all · 3 d ago").assertIsDisplayed()
        rule.onAllNodesWithText("Revoke")[0].performClick()
        assertEquals(listOf("r1"), revoked)
    }

    @Test fun whatIsAllowedRightNowHasRevokeAndTheLine() {
        val revoked = mutableListOf<String>()
        show(onRevoke = { revoked += it })
        rule.onNodeWithText("ALLOWED RIGHT NOW").performScrollTo().assertIsDisplayed()
        rule.onNodeWithText("~/Documents/quotes").performScrollTo().assertIsDisplayed()
        rule.onNodeWithText("Write access · by you · 1 h ago").performScrollTo().assertIsDisplayed()
        // The rule comes first on the page, the live grant second.
        rule.onAllNodesWithText("Revoke")[1].performScrollTo().performClick()
        assertEquals(listOf("g1"), revoked)
    }

    @Test fun whileOneIsBeingRevokedNoOtherRevokeIsLive() {
        val revoked = mutableListOf<String>()
        show(revoking = "g1", onRevoke = { revoked += it })
        rule.onNodeWithText("Revoking...").assertIsDisplayed()
        rule.onAllNodesWithText("Revoke")[0].performClick()
        assertEquals(emptyList<String>(), revoked)
    }

    @Test fun anEmptyPageSaysThereIsNothingTakenOnTrust() {
        show(AccessData(loaded = true, summary = data.summary, rules = emptyList(), grants = emptyList()))
        rule.onNodeWithText("No standing rules yet.").assertIsDisplayed()
        rule.onNodeWithText("No active grants right now.").assertIsDisplayed()
        rule.onNodeWithText("No past access requests yet.").assertIsDisplayed()
    }

    @Test fun historyIsOneRowThatOpens() {
        show()
        rule.onNodeWithText("HISTORY").performScrollTo().assertIsDisplayed()
        rule.onNodeWithText("1 decision").performScrollTo().assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithText("/tmp/old").fetchSemanticsNodes().size)
        rule.onNodeWithText("1 decision").performScrollTo().performClick()
        rule.onNodeWithText("/tmp/old").performScrollTo().assertIsDisplayed()
        rule.onNodeWithText("Revoked · yesterday").performScrollTo().assertIsDisplayed()
    }

    @Test fun aFailedRevokeSaysSo() {
        show(revokeFailed = true)
        rule.onNodeWithText("Couldn't revoke grant.").assertIsDisplayed()
    }

    @Test fun theSafetyPageHasOneRowThatOpensAccess() {
        var opened = 0
        rule.setContent { HqTheme { AccessRow { opened++ } } }
        rule.onNodeWithText("Access").assertIsDisplayed()
        rule.onNodeWithText("What HQ may do without asking you, and how to take it back.").assertIsDisplayed()
        rule.onNodeWithText("Access").performClick()
        assertEquals(1, opened)
    }

    @Test fun accessIsOneLevelUnderSafetyAndALinkNameOpensItThere() {
        assertEquals(SettingsPage.Safety, SettingsRoutes.PARENT[SettingsPage.Access])
        assertEquals(listOf(SettingsPage.Safety, SettingsPage.Access), SettingsRoutes.stack("access"))
        assertEquals(true, "access" in SettingsRoutes.NAMES)
    }
}
