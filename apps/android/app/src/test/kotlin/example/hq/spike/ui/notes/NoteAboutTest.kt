package example.hq.spike.ui.notes

import example.hq.spike.R
import example.hq.spike.data.NoteHistoryWire
import example.hq.spike.data.NoteVersion
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class NoteAboutTest {
    private fun version(kind: String, current: Boolean = true, actor: String? = null, review: String = "unreviewed", unattributed: Boolean = false) =
        NoteVersion(1, current, actor, kind, "2026-12-22T10:00:00+00:00", unattributed, review, null)

    @Test fun `versions are read as HQ lists them`() {
        val read = NoteHistoryWire.versions(
            JSONObject(
                """{"versions":[{"id":7,"is_current":true,"actor":"scout","source_kind":"agent","written_at":"2026-12-22T10:00:00+00:00","review_state":"disputed","review_reason":"Wrong date"},
                {"id":3,"is_current":false,"actor":null,"source_kind":"human","written_at":"2026-12-01T10:00:00+00:00","review_state":"accepted"}]}""",
            ),
        )
        assertEquals(listOf(7L, 3L), read.map { it.id })
        assertEquals("Wrong date", read[0].reviewReason)
        assertNull(read[1].actor)
        assertEquals(emptyList<NoteVersion>(), NoteHistoryWire.versions(JSONObject("{}")))
    }

    @Test fun `only HQ's change that is still the note can be put back`() {
        val mine = version("human")
        val old = version("agent", current = false)
        val live = version("agent")
        assertEquals(live, AboutRules.changeToPutBack(listOf(live, mine)))
        assertNull(AboutRules.changeToPutBack(listOf(mine, old)))
        assertNull(AboutRules.changeToPutBack(emptyList()))
    }

    @Test fun `who wrote it reads as on the web`() {
        assertEquals(R.string.note_who_you to null, AboutRules.who(version("human")))
        assertEquals(R.string.note_who_hq to null, AboutRules.who(version("agent", actor = "HQ")))
        assertEquals(R.string.note_who_helper to "scout", AboutRules.who(version("agent", actor = "scout")))
        assertEquals(R.string.note_who_hq to null, AboutRules.who(version("system")))
        assertEquals(R.string.note_who_imported to null, AboutRules.who(version("imported")))
        assertEquals(R.string.note_who_unknown to null, AboutRules.who(version("agent")))
        assertEquals(R.string.note_who_unknown to null, AboutRules.who(version("human", unattributed = true)))
    }

    @Test fun `review words and places`() {
        assertEquals(R.string.note_review_accepted, AboutRules.review(version("agent", review = "accepted")))
        assertEquals(R.string.note_review_unreviewed, AboutRules.review(version("agent")))
        assertEquals(R.string.note_review_unknown, AboutRules.review(version("agent", review = "accepted", unattributed = true)))
        assertEquals(listOf(R.string.note_history_now, R.string.note_history_before, R.string.note_history_first), (0..2).map { AboutRules.place(it, 3) })
        assertEquals(R.string.note_history_now, AboutRules.place(0, 1))
    }
}
