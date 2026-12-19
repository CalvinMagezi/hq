package example.hq.spike.data

import java.io.File
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class EdgeMergeRequestTest {
    @get:Rule val dir = TemporaryFolder()

    @Test
    fun mergeRequestWaitsInTheOutboxForItsThreadWhenTheSocketIsDown() {
        val box = ChatOutbox(File(dir.root, "chat_outbox.json"))
        assertTrue(box.queueEdgeMerge("thread-1", "Merge https://example.com/pr/1", 42L))
        val e = box.all().single()
        assertEquals("thread-1", e.threadId)
        assertEquals("Merge https://example.com/pr/1", e.content)
        assertEquals("edge-merge-42", e.clientId)
    }

    @Test
    fun aFullOutboxReportsFailureInsteadOfDroppingTheRequest() {
        val box = ChatOutbox(File(dir.root, "chat_outbox.json"))
        var t = 0L
        while (box.add(ChatOutbox.Entry("x${t++}", "t", "c", "c", emptyList(), 1L)) == ChatOutbox.Added.Ok) { }
        assertFalse(box.queueEdgeMerge("thread-1", "merge", 99L))
    }

    @Test
    fun scopeWarningComesFromTheFullOutOfScopeListEvenWhenFilesAreCapped() {
        val payload = JSONObject(
            """{"files":60,"added":3,"removed":1,"changed":[{"path":"src/a.rs","added":3,"removed":1}],
               "more":59,"out_of_scope":["docs/x.md","docs/y.md"]}""",
        )
        val s = EdgeDiffSummary.from(payload)!!
        assertFalse(s.files.any { it.outOfScope })
        assertEquals(2, s.outOfScopeCount)
        assertTrue(s.hasOutOfScope)
    }

    @Test
    fun noWarningWhenNothingIsOutOfScope() {
        val s = EdgeDiffSummary.from(JSONObject("""{"files":1,"changed":[{"path":"a","added":1,"removed":0}],"out_of_scope":[]}"""))!!
        assertFalse(s.hasOutOfScope)
    }
}
