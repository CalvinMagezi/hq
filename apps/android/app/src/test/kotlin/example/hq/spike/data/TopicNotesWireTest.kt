package example.hq.spike.data

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Vault V3: the notes and folders of a topic, the topics of a note, and which pins HQ reads (docs/TOPICS_CONTRACT.md section 10, docs/PINNED_NOTES.md). */
class TopicNotesWireTest {
    private val topic = """{"id":"tp1","tag":"site","name":"Website","state":"open","kept_open":false,"created_at":"2026-12-01T00:00:00Z","last_activity_at":"2026-12-05T10:00:00Z","message_count":52,"folded":false,"needs_owner":false,"running":false}"""

    @Test fun aTopicPageCarriesItsNotesAndFolders() {
        val d = TopicsWire.detail(
            """{"topic":$topic,"stretches":1,"tasks":[],"sessions":[],"pull_requests":[],"related":[],
              "notes":{"items":[
                {"path":"Notebooks/Projects/Site/Plan.md","title":"Plan","mtime":"2026-12-05T09:00:00+00:00","source":"owner"},
                {"path":"Notebooks/Projects/Site/Runs/1.md","title":"","mtime":"2026-12-04T09:00:00+00:00","source":"folder"},
                {"path":"Notebooks/Tasks/x.md","title":"X","mtime":"2026-12-03T09:00:00+00:00","source":"task"},
                {"title":"no path"}],"total":14,"partial":true},
              "folders":["Notebooks/Projects/Site"]}""",
        )!!
        val notes = d.notes!!
        assertEquals(3, notes.items.size)
        assertEquals(14, notes.total)
        assertTrue(notes.partial)
        assertEquals(listOf(NoteSource.Owner, NoteSource.Folder, NoteSource.Task), notes.items.map { it.source })
        assertEquals(listOf("Notebooks/Projects/Site"), d.folders)
    }

    @Test fun anOlderServersTopicPageHasNoNotes() {
        val d = TopicsWire.detail("""{"topic":$topic,"stretches":0,"tasks":[],"sessions":[],"pull_requests":[],"related":[]}""")!!
        assertNull(d.notes)
        assertTrue(d.folders.isEmpty())
    }

    @Test fun aSourceThisAppDoesNotKnowReadsAsFolder() {
        assertEquals(NoteSource.Folder, NoteSource.of("somethingnew"))
        assertEquals(NoteSource.Folder, NoteSource.of(null))
    }

    @Test fun aPageOfNotesReadsAndAnEmptyBodyIsNoNotes() {
        val p = TopicNotesWire.page("""{"items":[{"path":"Notebooks/a.md","title":"A","mtime":"2026-12-05T09:00:00+00:00","source":"task"}],"total":1,"partial":false}""")
        assertEquals(1, p.items.size)
        assertFalse(p.partial)
        assertEquals(0, TopicNotesWire.page("{}").items.size)
    }

    @Test fun topicsOfANoteAreAbsentWhileTopicsAreOffAndEmptyWhenInNone() {
        assertNull(TopicNotesWire.topicsOf(JSONObject("""{"path":"Notebooks/a.md","content":"x"}""")))
        assertEquals(emptyList<TopicRef>(), TopicNotesWire.topicsOf(JSONObject("""{"path":"Notebooks/a.md","topics":[]}""")))
        val in2 = TopicNotesWire.topicsOf(JSONObject("""{"topics":[{"id":"tp1","tag":"site","name":"Website"},{"id":"tp2","tag":"hq","name":"HQ"}]}"""))!!
        assertEquals(listOf("site", "hq"), in2.map { it.tag })
    }

    @Test fun aNoteReadCarriesItsTopics() {
        val on = NoteWire.body(JSONObject("""{"path":"Notebooks/a.md","content":"hi","topics":[{"id":"tp1","tag":"site","name":"Website"}]}"""), "Notebooks/a.md")
        assertEquals(1, on.topics?.size)
        val off = NoteWire.body(JSONObject("""{"path":"Notebooks/a.md","content":"hi"}"""), "Notebooks/a.md")
        assertNull(off.topics)
    }

    @Test fun thePinnedReportMarksWhichPinsHqReads() {
        val r = PinnedWire.report(
            """{"notes":[{"path":"Notebooks/Projects/x/a.md","title":"A","hqReads":true},{"path":"Notebooks/b.md","title":"B","hqReads":false},{"path":"Notebooks/c.md","title":"C"}],
              "hqReads":[{"path":"Notebooks/Projects/x/a.md","title":"A","listed":true},{"path":"_plans/p.md","title":"A plan","listed":false},{"title":"no path"}],
              "hqReadsCap":10}""",
        )
        assertEquals(listOf(true, false, false), r.notes.map { it.hqReads })
        assertEquals(10, r.cap)
        assertEquals(listOf("Notebooks/Projects/x/a.md", "_plans/p.md"), r.reads.map { it.path })
        assertEquals(listOf("_plans/p.md"), r.reads.filterNot { it.listed }.map { it.path })
    }

    @Test fun anOlderHqSendsNoMarks() {
        val r = PinnedWire.report("""{"notes":[{"path":"Notebooks/a.md","title":"A"}]}""")
        assertEquals(0, r.cap)
        assertTrue(r.reads.isEmpty())
        assertFalse(r.notes.single().hqReads)
        assertNotNull(r.notes.single())
    }
}
