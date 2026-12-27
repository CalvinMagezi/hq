package example.hq.spike.ui.chat

import example.hq.spike.data.WorkMeta
import java.time.Instant
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SavedMemoriesTest {
    @Test fun aReplyNamesItsTurn() {
        assertEquals("m-1", WorkMeta.from(JSONObject("""{"turn":"m-1"}""")).turn)
        assertNull(WorkMeta.from(JSONObject("""{"turn":"  "}""")).turn)
        assertNull(WorkMeta.from(null).turn)
    }

    @Test fun theTurnIsAskedAboutByItsOwnersMessageAndAMemoryIsForgottenById() {
        assertEquals("/api/memory/saved?turn=m%2F1", SavedMemories.path("m/1"))
        assertEquals("/api/memory/12/forget", SavedMemories.forgetPath(12))
    }

    @Test fun aBadEntryShowsNoLine() {
        val answer = JSONObject("""{"saved":[{"id":4,"summary":" Ships on Thursdays "},{"id":5},{"summary":"no id"},{"id":6,"summary":""}]}""")
        assertEquals(listOf(SavedMemories.Saved(4, "Ships on Thursdays")), SavedMemories.parse(answer))
        assertTrue(SavedMemories.parse(JSONObject("{}")).isEmpty())
    }

    @Test fun aChangedNoteIsAskedAboutAndAnOlderServerAsksNothing() {
        val answer = JSONObject("""{"saved":[],"changed":[{"new_id":9,"old_id":4,"new":"Delivery is Friday","old":"Delivery is Thursday"},{"new_id":9,"new":"x","old":"y"}]}""")
        val found = SavedMemories.answer(answer)
        assertEquals(listOf(SavedMemories.Change(9, 4, "Delivery is Friday", "Delivery is Thursday")), found.changed)
        assertFalse(found.empty)
        assertEquals("/api/memory/changes/9/4", SavedMemories.changePath(found.changed[0]))
        assertTrue(SavedMemories.answer(JSONObject("""{"saved":[]}""")).empty)
    }

    @Test fun anOldReplyIsNotAskedAboutAndAJustFinishedOneIsWatched() {
        val now = Instant.parse("2026-12-07T12:00:00Z")
        assertTrue(SavedMemories.wanted("", now))
        assertTrue(SavedMemories.wanted("2026-12-06T12:00:00Z", now))
        assertFalse(SavedMemories.wanted("2026-12-01T12:00:00Z", now))
        assertTrue(SavedMemories.fresh("2026-12-07T11:59:30Z", now))
        assertFalse(SavedMemories.fresh("2026-12-07T11:00:00Z", now))
    }
}
