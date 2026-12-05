package example.hq.spike.ui.notes

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class ListKeysTest {
    @Test fun rowsThatDifferKeepTheirOwnKey() {
        assertEquals(listOf("a", "b"), ListKeys.unique(listOf("a", "b")) { it })
    }

    @Test fun repeatedRowsGetDistinctKeys() {
        val keys = ListKeys.unique(listOf("a", "a", "b", "a")) { it }
        assertEquals(keys.size, keys.toSet().size)
        assertEquals("a", keys[0])
    }

    @Test fun aRepeatCannotCollideWithARowThatLooksLikeIt() {
        val keys = ListKeys.unique(listOf("a", "a", "a#2")) { it }
        assertEquals(3, keys.toSet().size)
    }

    @Test fun twoIdenticalBrokenLinksInOneNoteDoNotShareAKey() {
        val a = HealthItem("Notebooks/Agent-Wiki/log.md", "[[wikilinks]]", null, null, false)
        val keys = ListKeys.unique(listOf(a, a.copy())) { it.note + "|" + it.text }
        assertEquals(2, keys.toSet().size)
    }

    @Test fun aRemovedRowAboveDoesNotRenameTheOnesBelow() {
        val before = ListKeys.unique(listOf("x", "a", "a")) { it }
        val after = ListKeys.unique(listOf("a", "a")) { it }
        assertEquals(before.takeLast(2), after)
        assertTrue(after.first() == "a")
    }
}
