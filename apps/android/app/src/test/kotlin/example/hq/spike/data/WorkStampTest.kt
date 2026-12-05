package example.hq.spike.data

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class WorkStampTest {
    @Test fun readsIdsAndKindAndDropsWhatNamesNothing() {
        val s = WorkStamp.from(JSONObject("""{"session_id":"s1","task_id":"t1","kind":"drive_on"}"""))
        assertEquals(WorkStamp("s1", "t1", null, WorkKind.DriveOn), s)
        assertNull(WorkStamp.from(JSONObject("""{"kind":"driver_update"}""")))
        assertNull(WorkStamp.from(null))
    }

    @Test fun aKindThisAppDoesNotKnowReadsAsOther() {
        assertEquals(WorkKind.Other, WorkStamp.from(JSONObject("""{"session_id":"s","kind":"from_the_future"}"""))?.kind)
        assertEquals(WorkKind.Other, WorkStamp.from(JSONObject("""{"session_id":"s"}"""))?.kind)
    }

    @Test fun aNoticeNeedsAKind() {
        assertEquals(NoticeMeta("drive_on", "s1", "T-4"), NoticeMeta.from(JSONObject("""{"kind":"drive_on","subject":"s1","display_id":"T-4"}""")))
        assertNull(NoticeMeta.from(JSONObject("""{"subject":"s1"}""")))
    }

    @Test fun aSavedMessageCarriesItsStampItsNoticeAndItsDriverSession() {
        val m = StoredMessage.from(
            JSONObject(
                """{"message_id":"m1","thread_id":"t","role":"assistant","content":"Sent to hs-claude-abc123","created_at":"2026-12-04T10:00:00Z",
                "meta":{"work":{"session_id":"s1","kind":"driver_update"},"notice":{"kind":"drive_on","subject":"s1"},"driver":{"session_id":"s1"}}}""",
            ),
        )
        assertEquals(WorkMeta(WorkStamp("s1", null, null, WorkKind.DriverUpdate), NoticeMeta("drive_on", "s1", null), "s1"), m.workMeta)
    }

    @Test fun aMessageWithNoMetaHasNoStamp() {
        val m = StoredMessage.from(JSONObject("""{"message_id":"m1","role":"user","content":"hi"}"""))
        assertEquals(WorkMeta(), m.workMeta)
    }

    @Test fun anOddMetaIsDroppedNotAnError() {
        val m = StoredMessage.from(JSONObject("""{"message_id":"m1","role":"assistant","content":"x","meta":{"work":"nope","notice":5,"driver":[]}}"""))
        assertEquals(WorkMeta(), m.workMeta)
    }
}
