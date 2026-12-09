package example.hq.spike.ui.tasks

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class KeptDraftsTest {
    @Test fun whatWasTypedComesBackForThatTaskOnly() {
        val kept = KeptDrafts()
        kept.keep("a", mapOf("comment" to "Call the buyer first"))
        assertEquals(mapOf("comment" to "Call the buyer first"), kept.of("a"))
        assertTrue(kept.of("b").isEmpty())
    }

    @Test fun blankBoxesAreNotKept() {
        val kept = KeptDrafts()
        kept.keep("a", mapOf("comment" to "  ", "sub" to ""))
        assertTrue(kept.of("a").isEmpty())
    }

    @Test fun closingWithNothingTypedForgetsWhatWasKept() {
        val kept = KeptDrafts()
        kept.keep("a", mapOf("comment" to "draft"))
        kept.keep("a", emptyMap())
        assertTrue(kept.of("a").isEmpty())
    }

    @Test fun onlyTheNewestTasksAreKept() {
        val kept = KeptDrafts(max = 2)
        kept.keep("a", mapOf("comment" to "1"))
        kept.keep("b", mapOf("comment" to "2"))
        kept.keep("c", mapOf("comment" to "3"))
        assertTrue(kept.of("a").isEmpty())
        assertEquals(mapOf("comment" to "2"), kept.of("b"))
        assertEquals(mapOf("comment" to "3"), kept.of("c"))
    }
}
