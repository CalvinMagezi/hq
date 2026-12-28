package online.agenthq.keys

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ClipboardTest {
    private val history = ClipHistory()
    private val start = 1_000_000_000L
    private fun texts(now: Long) = history.list(now).map { it.text }

    @Test
    fun secretsAreNeverKept() {
        val secrets = listOf(
            "482913", "482 913", "G-482913", "12345",
            "Your verification code is 482913. Do not share it.",
            "MTN MoMo PIN: 40517",
            "password: canary-word",
            "Tr0ub4dor&3", "canary2024", "P@ssword!", "a8f3k2m9q1x7",
            // Made-up keys, joined here so no scanner mistakes this file for a leak.
            "sk" + "-canaryCANARY0123456789", "ghp" + "_canary0123456789canary",
            "eyJ" + "jYW5hcnk.eyJjYW5hcnk.c2lnbmF0dXJl",
            "-----BEGIN OPENSSH " + "PRIVATE KEY-----\nAAAA",
            "4111 1111 1111 1111",
            "https://example.com/reset?token=canary",
            "postgres://admin:canary@db.example.com/app",
            "abandon ability able about above absent absorb abstract absurd abuse access accident",
            // Shaped a little like a path or a name, and still a secret.
            "cAnArY/xQ9zT4mB/pLr7VwN", "canary/x9qz2024k", "river/canary2024!",
            "https://example.com/report.pdf?token=canary",
            // A code inside a long message or note.
            "Dear customer, ".repeat(40) + "your verification code is 482913. Thank you.",
            "Weekly notes. ".repeat(40) + "\nMoMo PIN 40517\n" + "More notes. ".repeat(40),
        )
        for ((i, secret) in secrets.withIndex()) {
            assertFalse(secret, history.offer(secret, start + i, start + i))
        }
        assertEquals(emptyList<String>(), texts(start + 100))
        assertFalse("canary" in history.save().lowercase())
    }

    @Test
    fun everydayCopiesAreKept() {
        val kept = listOf(
            "0772 123 456", "+256772123456", "https://example.com/a/page-2", "someone@example.com",
            "Meet at Acacia mall at 4, bring the receipts.", "UBA 123X", "Plot 14, Kira Road", "UGX 250,000",
            "example.com", "Hello",
        )
        for ((i, text) in kept.withIndex()) assertTrue(text, history.offer(text, start + i, start + i))
    }

    @Test
    fun namesOfThingsAreKept() {
        val kept = listOf(
            "Notebooks/Projects/Agent-HQ/Live-Eval-Scorecard-2026-12-27.md",
            "Notebooks/Projects/Agent-HQ/Token-Budget-2026-12-04.md",
            "Notebooks/Projects/2026-plans", "~/.local/share/agent-hq", "report_v2.pdf",
            "v0.9.2-main.1563", "PERSONAL-INBOX-482",
        )
        for ((i, text) in kept.withIndex()) assertTrue(text, history.offer(text, start + i, start + i))
    }

    @Test
    fun aWholeNoteIsKeptThoughItSaysCodeAndCarriesADate() {
        val note = "This note records one run of the coding worker.\n" + "It edited a test and CI passed. ".repeat(250) +
            "\n- `helper_scorecard` for the 30-day code window, checked 2026-12-27."
        assertTrue(history.offer(note, start, start))
        assertEquals(note, ClipHistory().apply { load(history.save()) }.list(start + 1).single().text)
    }

    @Test
    fun unpinnedCopiesLapseAndPinnedOnesStay() {
        history.offer("keep me", start, start)
        history.offer("short lived", start + 1, start + 1)
        history.togglePin("keep me", start + 2)
        assertEquals(listOf("keep me", "short lived"), texts(start + 3))
        assertEquals(listOf("keep me"), texts(start + ClipHistory.KEEP_MS + 10))
    }

    @Test
    fun aRemovedCopyDoesNotComeBackFromTheSystemClipboard() {
        history.offer("once", start, start)
        history.remove("once")
        assertFalse(history.offer("once", start, start + 5))
        assertTrue(history.offer("once", start + 10, start + 10))
    }

    @Test
    fun savedHistoryComesBackWithItsPins() {
        history.offer("two\nlines of text", start, start)
        history.togglePin("two\nlines of text", start)
        history.offer("plain", start + 1, start + 1)
        val again = ClipHistory().apply { load(history.save()) }
        assertEquals(history.list(start + 2), again.list(start + 2))
        assertFalse(again.offer("plain", start + 1, start + 3))
    }

    @Test
    fun onlyAJustMadeCopyIsOfferedAboveTheKeys() {
        history.offer("fresh", start, start)
        assertEquals("fresh", history.fresh(start + 1)?.text)
        assertNull(history.fresh(start + ClipHistory.FRESH_MS))
    }

    @Test
    fun theListIsBounded() {
        repeat(30) { history.offer("note number $it here", start + it, start + it) }
        assertEquals(ClipHistory.MAX_RECENT, history.list(start + 40).size)
    }

    @Test
    fun aPastedCopyIsNotOfferedAgainButANewOneIs() {
        history.offer("first", start, start)
        history.pasted(start)
        assertNull(history.fresh(start + 1))
        assertEquals(listOf("first"), texts(start + 1))
        history.offer("second", start + 2, start + 2)
        assertEquals("second", history.fresh(start + 3)?.text)
    }

    @Test
    fun aNoteShowsAsOneLineWithoutItsGaps() {
        assertEquals("Line one Line two Line five", onOneLine("\n  Line one\nLine two\n\n\n\tLine five  ", 200))
        assertEquals("abc d", onOneLine("abc   def", 5))
    }
}
