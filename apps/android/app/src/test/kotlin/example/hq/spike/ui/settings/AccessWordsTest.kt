package example.hq.spike.ui.settings

import example.hq.spike.data.SandboxGrant
import example.hq.spike.data.SandboxGrantsSummary
import example.hq.spike.data.SandboxSummaryResponse
import example.hq.spike.testing.testWords
import java.time.Instant
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** The numbers, lists and lines of the Access page. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class AccessWordsTest {
    @org.junit.Before fun english() = java.util.Locale.setDefault(java.util.Locale.ENGLISH)

    private val w = testWords()
    private val now = Instant.parse("2026-10-21T12:00:00Z")

    private fun grant(
        id: String, state: String = "active", capability: String = "fs_write", resource: String = "~/Documents/quotes", decidedBy: String = "owner",
        scope: String = "session", session: String = "s1", decidedAt: Long? = null, requestedAt: Long = 0L,
    ) = SandboxGrant(id, session, null, "", "", capability, resource, state, decidedBy, "", "", requestedAt, decidedAt, null, null, null, scope)

    private fun summary(policy: Int, asked: Int, refused: Int) =
        SandboxSummaryResponse(7, SandboxGrantsSummary(approvedByPolicy = policy, approvedByOwner = 0, askedOwner = asked, declined = 0, refused = refused, standingRules = 0))

    // ---------------------------------------------------------------- the tiles

    @Test fun theTilesAreTheNumbersOfTheWeeklySummaryLine() {
        val tiles = AccessWords.tiles(summary(12, 4, 1))!!
        assertEquals(listOf(12, 4, 1), tiles.map { it.value })
        assertEquals(
            listOf(example.hq.spike.R.string.grants_tile_allowed, example.hq.spike.R.string.grants_tile_asked, example.hq.spike.R.string.grants_tile_refused),
            tiles.map { it.label },
        )
    }

    @Test fun withNoAnswerThereAreNoTilesRatherThanZeros() {
        assertNull(AccessWords.tiles(null))
    }

    @Test fun zeroIsAnAnswer() {
        assertEquals(listOf(0, 0, 0), AccessWords.tiles(summary(0, 0, 0))!!.map { it.value })
    }

    // ---------------------------------------------------------------- the lists

    @Test fun allowedRightNowIsLiveGrantsNotRulesNotWaitingNotProfiles() {
        val list = listOf(
            grant("live"), grant("old", state = "revoked"), grant("wait", state = "pending"),
            grant("rule", scope = "repo", session = "repo:example/shop"), grant("profile", capability = "profile"),
            grant("task-rule", session = "task:FR-1"),
        )
        assertEquals(listOf("live"), AccessWords.allowedNow(list).map { it.id })
    }

    @Test fun historyIsWhatNoLongerHoldsNewestFirst() {
        val list = listOf(
            grant("a", state = "revoked", decidedAt = 100), grant("b", state = "refused", decidedAt = 300), grant("c", state = "expired", decidedAt = null, requestedAt = 200),
            grant("live"), grant("wait", state = "pending"), grant("rule", state = "revoked", scope = "repo"),
        )
        assertEquals(listOf("b", "c", "a"), AccessWords.history(list).map { it.id })
    }

    @Test fun onlyLiveRulesAreListed() {
        val rules = listOf(grant("r1", scope = "repo"), grant("r2", scope = "repo", state = "revoked"), grant("r3", scope = "task"))
        assertEquals(listOf("r1", "r3"), AccessWords.liveRules(rules).map { it.id })
    }

    // ---------------------------------------------------------------- when

    @Test fun aStampInSecondsOrMillisecondsIsTheSameMoment() {
        val seconds = now.epochSecond
        assertEquals(now, AccessWords.moment(seconds))
        assertEquals(now, AccessWords.moment(now.toEpochMilli()))
        assertNull(AccessWords.moment(null))
        assertNull(AccessWords.moment(0))
    }

    @Test fun theAgeIsInTheUnitThatReadsBest() {
        fun ago(secondsBefore: Long) = AccessWords.ago(w, now.epochSecond - secondsBefore, now)
        assertEquals("just now", ago(20))
        assertEquals("5 min ago", ago(5 * 60))
        assertEquals("3 h ago", ago(3 * 3600))
        assertEquals("yesterday", ago(30 * 3600))
        assertEquals("4 d ago", ago(4 * 86400))
        assertEquals("", AccessWords.ago(w, null, now))
    }

    // ---------------------------------------------------------------- the lines

    @Test fun aLiveGrantSaysWhatItAllowsWhoAllowedItAndWhen() {
        val g = grant("a", decidedAt = now.epochSecond - 300)
        assertEquals("Write access · by you · 5 min ago", AccessWords.grantLine(w, g, now))
        assertEquals("Network host · by policy · 5 min ago", AccessWords.grantLine(w, g.copy(capability = "egress", decidedBy = "policy"), now))
    }

    @Test fun aGrantWithNoTimeLeavesTheTimeOut() {
        assertEquals("Write access · by you", AccessWords.grantLine(w, grant("a"), now))
    }

    @Test fun aStandingRuleSaysItWasAllowedOnceAndForAll() {
        val rule = grant("r", scope = "repo", decidedAt = now.epochSecond - 3 * 86400)
        assertEquals("Allowed once and for all · 3 d ago", AccessWords.ruleLine(w, rule, now))
        assertEquals("Allowed once and for all", AccessWords.ruleLine(w, grant("r", scope = "repo"), now))
    }

    @Test fun aHistoryLineNamesHowItEnded() {
        val g = grant("a", state = "revoked", decidedAt = now.epochSecond - 2 * 86400)
        assertEquals("Revoked · 2 d ago", AccessWords.historyLine(w, g, now))
        assertEquals("Refused", AccessWords.historyLine(w, grant("b", state = "refused"), now))
    }

    @Test fun aLearnedRuleLineGivesMadeUsedAndLapse() {
        val at = now.epochSecond
        val used = example.hq.spike.data.LearnedRule(1, "acme/widgets:feat-a", at - 86_400, at - 3_600, at + 86_400 * 30)
        val line = AccessWords.learnedRuleLine(w, used, now)
        assertTrue(line, line.startsWith("Made ") && line.contains("Last used ") && line.contains("Lapses "))
        val never = AccessWords.learnedRuleLine(w, used.copy(lastUsedAt = null), now)
        assertTrue(never, never.contains("Not used yet") && !never.contains("Last used"))
        // A moment HQ did not give is left out, never printed as 1970.
        val undated = AccessWords.learnedRuleLine(w, used.copy(createdAt = 0, expiresAt = 0, lastUsedAt = null), now)
        assertEquals("Not used yet", undated)
    }
}
