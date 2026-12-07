package example.hq.spike.ui.chat

import example.hq.spike.data.ChangedNotes
import example.hq.spike.data.WorkMeta
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class TurnUndoTest {
    @Test fun aReplyThatChangedNotesNamesItsTurn() {
        val meta = JSONObject("""{"changed_notes":{"count":3,"paths":["Notebooks/a.md"],"turn":" m-1 "}}""")
        assertEquals(ChangedNotes("m-1", 3), WorkMeta.from(meta).changedNotes)
    }

    @Test fun aTurnThatOnlyMovedTopicsOrClearedTheInboxStillHasALine() {
        assertEquals(ChangedNotes("m-3", 0, 2), WorkMeta.from(JSONObject("""{"changed_notes":{"count":0,"items":2,"turn":"m-3"}}""")).changedNotes)
        assertNull(WorkMeta.from(JSONObject("""{"changed_notes":{"count":0,"items":0,"turn":"m-3"}}""")).changedNotes)
    }

    @Test fun aBadValueShowsNoLine() {
        assertNull(WorkMeta.from(JSONObject("""{"changed_notes":{"count":0,"turn":"m-1"}}""")).changedNotes)
        assertNull(WorkMeta.from(JSONObject("""{"changed_notes":{"count":2}}""")).changedNotes)
        assertNull(WorkMeta.from(JSONObject("""{"changed_notes":"3"}""")).changedNotes)
        assertNull(WorkMeta.from(null).changedNotes)
    }

    @Test fun theStatusAnswersHowManyNotesUndoWouldTakeBack() {
        assertEquals(2, TurnUndo.undoable(JSONObject("""{"total":3,"undoable":2}""")))
        assertEquals(0, TurnUndo.undoable(JSONObject("""{"total":3}""")))
        assertEquals(0, TurnUndo.undoable(JSONObject("""{"undoable":-4}""")))
    }

    @Test fun theTurnIsAskedAboutByItsOwnersMessage() {
        assertEquals("/api/turn/undo?message_id=m%2F1", TurnUndo.path("m/1"))
        assertEquals("m-1", TurnUndo.body("m-1").getString("message_id"))
    }

    @Test fun oneSentenceSaysAllSomeOrNothingWasTakenBack() {
        fun line(answer: String) = TurnUndo.line(TurnUndo.result(JSONObject(answer)))
        assertEquals(TurnUndo.Line.All, line("""{"put_back":2,"removed":1,"left":0}"""))
        assertEquals(TurnUndo.Line.Some, line("""{"put_back":1,"removed":0,"left":2}"""))
        assertEquals(TurnUndo.Line.Nothing, line("""{"put_back":0,"removed":0,"left":3}"""))
        assertEquals(3, TurnUndo.result(JSONObject("""{"put_back":2,"removed":1,"left":0}""")).undone)
        // Topic moves and brought-back items count as taken back too.
        assertEquals(3, TurnUndo.result(JSONObject("""{"put_back":0,"removed":0,"topics":1,"restored":2,"left":0}""")).undone)
        assertEquals(TurnUndo.Line.All, line("""{"put_back":0,"removed":0,"topics":1,"restored":0,"left":0}"""))
    }
}
