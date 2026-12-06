package example.hq.spike.ui.settings

import java.time.Instant
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import example.hq.spike.testing.testWords

/** A route HQ answered with an error says what went wrong, and the Home rows agree with the page that opens from them. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class SettingsFailureWordsTest {
    private val now = Instant.parse("2026-10-21T12:00:00Z")

    @org.junit.Before fun english() = java.util.Locale.setDefault(java.util.Locale.ENGLISH)

    @Test fun aBrokenConfigIsNotCalledASwitchedOffPage() {
        val said = SettingsWords.pageProblem(testWords(), RouteFailure(500, "could not read the HQ config: bad indentation"))
        assertTrue(said, said.contains("code 500") && said.contains("could not read the HQ config"))
        assertFalse(said.contains("switched off"))
    }

    @Test fun aMissingRouteStillSaysThePageIsNotHere() {
        assertTrue(SettingsWords.pageProblem(testWords(), RouteFailure(404, "not found")).contains("not available here"))
        assertTrue(SettingsWords.pageProblem(testWords(), RouteFailure(501)).contains("not available here"))
        assertTrue(SettingsWords.notServed(RouteFailure(404)))
        assertFalse(SettingsWords.notServed(RouteFailure(500)))
    }

    @Test fun aRefusedSignInSaysSo() {
        assertTrue(SettingsWords.pageProblem(testWords(), RouteFailure(401)).contains("sign-in"))
    }

    @Test fun anErrorWithNoSentenceStillGivesTheCode() {
        assertTrue(SettingsWords.pageProblem(testWords(), RouteFailure(503)).contains("code 503"))
    }

    @Test fun aVeryLongSentenceIsCut() {
        val said = SettingsWords.pageProblem(testWords(), RouteFailure(500, "x".repeat(1_000)))
        assertTrue(said.length < 300)
    }

    @Test fun homeRowsSayHqCouldNotReadWhenItAnsweredWithAnError() {
        val snap = SettingsSnapshot(unavailable = setOf("settings", "budgets"), failures = mapOf("settings" to RouteFailure(500, "boom"), "budgets" to RouteFailure(404)))
        val rows = SettingsWords.home(testWords(), snap, now, emptyList(), loaded = true).flatMap { it.rows } + SettingsWords.accountRows(testWords(), snap) + SettingsWords.spendingRow(testWords(), snap)
        assertEquals("HQ could not read this", rows.first { it.page == SettingsPage.Keys }.status)
        assertEquals("HQ could not read this", rows.first { it.page == SettingsPage.Computers }.status)
        assertEquals("Not in this HQ", rows.first { it.page == SettingsPage.Spending }.status)
        assertEquals("No answer yet", rows.first { it.page == SettingsPage.Messaging }.status)
    }
}
