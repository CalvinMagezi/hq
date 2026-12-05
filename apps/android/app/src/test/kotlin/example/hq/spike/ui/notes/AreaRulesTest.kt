package example.hq.spike.ui.notes

import example.hq.spike.data.NoteSource
import example.hq.spike.data.TopicNote
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** The rules of a topic's page in the Vault. */
class AreaRulesTest {
    private fun note(path: String) = TopicNote(path, path, "", NoteSource.Owner)

    @Test fun aTopicNameNeedsALetterAndFitsEightyCharacters() {
        assertFalse(AreaRules.nameOk(""))
        assertFalse(AreaRules.nameOk("   "))
        assertTrue(AreaRules.nameOk(" Website "))
        assertTrue(AreaRules.nameOk("x".repeat(80)))
        assertFalse(AreaRules.nameOk("x".repeat(81)))
    }

    @Test fun anotherPageIsAddedWithEachNoteOnce() {
        val held = listOf(note("a"), note("b"))
        val next = AreaRules.append(held, listOf(note("b"), note("c")))
        assertEquals(listOf("a", "b", "c"), next.map { it.path })
    }

    @Test fun noRouteOrTopicsOffMeansNoTopicsHere() {
        assertTrue(AreaRules.noTopics(404))
        assertTrue(AreaRules.noTopics(409))
        assertFalse(AreaRules.noTopics(500))
        assertFalse(AreaRules.noTopics(0))
    }
}
