package example.hq.spike.ui.chat

import example.hq.spike.data.ToolStep
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** What a finished reply used: notes it read, pages it opened, the steps and the seconds. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class ReplyUsageTest {
    private var n = 0

    private fun step(name: String, args: String?, ms: Long? = null) = ToolStep("t${n++}", name, args, null, ms)

    @Test fun aNoteReadIsListedByItsName() {
        val u = ReplyUsages.of(listOf(step("vault_read", """{"path":"Projects/Supplier quotes/Supplier quote comparison.md"}""")))
        assertEquals(listOf(UsedNote("Projects/Supplier quotes/Supplier quote comparison.md", "Supplier quote comparison")), u.notes)
        assertTrue(u.pages.isEmpty())
    }

    @Test fun theSameNoteReadTwiceIsListedOnce() {
        val u = ReplyUsages.of(listOf(step("vault_read", """{"path":"a/b.md"}"""), step("vault_outline", """{"path":"a/b.md"}"""), step("vault_read_section", """{"path":"a/c.md"}""")))
        assertEquals(listOf("a/b.md", "a/c.md"), u.notes.map { it.path })
    }

    @Test fun aNoteWrittenIsNotSomethingHqUsed() {
        val u = ReplyUsages.of(listOf(step("vault_write_note", """{"path":"a/new.md","content":"x"}""")))
        assertTrue(u.notes.isEmpty())
        assertEquals(1, u.steps)
    }

    @Test fun aPageFetchedIsListedByHostAndPath() {
        val u = ReplyUsages.of(listOf(step("web_fetch", """{"url":"https://www.supplier.example.com/prices?x=1"}""")))
        assertEquals(listOf(UsedPage("https://www.supplier.example.com/prices?x=1", "supplier.example.com/prices")), u.pages)
    }

    @Test fun aSearchIsNotASource() {
        val u = ReplyUsages.of(listOf(step("web_search", """{"query":"quotes"}""")))
        assertTrue(u.pages.isEmpty())
        assertEquals(1, u.steps)
    }

    @Test fun anAddressThatIsNotAWebPageIsLeftOut() {
        val u = ReplyUsages.of(listOf(step("web_fetch", """{"url":"file:///etc/passwd"}"""), step("web_fetch", """{"url":""}"""), step("web_fetch", null)))
        assertTrue(u.pages.isEmpty())
    }

    @Test fun theGatewayWrapperIsSeenThrough() {
        val u = ReplyUsages.of(listOf(step("hq_call", """{"tool":"vault_read","args":{"path":"x/y.md"}}""")))
        assertEquals(listOf("x/y.md"), u.notes.map { it.path })
    }

    @Test fun stepsAreCountedTheWayTheWhatIDidLineCountsThem() {
        // A run of the same line reads once, so three note reads in a row are one step.
        val u = ReplyUsages.of(listOf(step("task_list", null), step("task_list", null), step("task_list", null), step("web_search", """{"query":"a"}""")))
        assertEquals(2, u.steps)
    }

    @Test fun theSecondsAreTheStepsAddedUpAndRounded() {
        assertEquals(14, ReplyUsages.of(listOf(step("web_search", null, 9_200), step("vault_read", """{"path":"a.md"}""", 4_800))).seconds)
        assertEquals(1, ReplyUsages.of(listOf(step("web_search", null, 40))).seconds)
    }

    @Test fun noTimingMeansNoSeconds() {
        assertNull(ReplyUsages.of(listOf(step("web_search", null, null))).seconds)
        assertNull(ReplyUsages.of(listOf(step("web_search", null, 0))).seconds)
    }

    @Test fun aReplyThatDidNothingHasNothingToShow() {
        val u = ReplyUsages.of(emptyList())
        assertTrue(u.isEmpty)
        assertFalse(ReplyUsages.of(listOf(step("web_search", null))).isEmpty)
    }

    @Test fun titlesAndLabelsAreCutToFit() {
        assertEquals("b", ReplyUsages.titleOf("a/b.md"))
        assertEquals("plain", ReplyUsages.titleOf("plain"))
        val long = "https://example.com/" + "x".repeat(100)
        assertEquals(60, ReplyUsages.labelOf(long).length)
        assertTrue(ReplyUsages.labelOf(long).endsWith("…"))
        assertEquals("example.com", ReplyUsages.labelOf("https://example.com/"))
    }
}
