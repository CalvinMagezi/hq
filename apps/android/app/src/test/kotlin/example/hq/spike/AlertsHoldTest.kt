package example.hq.spike

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Test

/** Which items the phone leaves unposted for now: questions put off until later, and whatever HQ holds for the owner's quiet hours. */
class AlertsHoldTest {
    private fun item(status: String? = null, held: Boolean? = null): JSONObject {
        val o = JSONObject().put("kind", "action_needed")
        if (held != null) o.put("held", held)
        if (status != null) o.put("metadata", JSONObject().put("ask", JSONObject().put("ask_id", "a").put("status", status)))
        return o
    }

    @Test
    fun aQuestionPutOffIsHeldUntilItsTimeComesAndAnswerableOnesAreNot() {
        val items = linkedMapOf("snoozed" to item("snoozed"), "parked" to item("parked"), "pending" to item("pending"), "plain" to item())
        assertEquals(listOf("snoozed"), example.hq.spike.AlertsSilenced.putOff(items))
    }

    @Test
    fun onlyWhatHqMarksHeldIsHeldAndAnOlderHqHoldsNothing() {
        val items = linkedMapOf("night" to item(held = true), "day" to item(held = false), "old" to item())
        assertEquals(listOf("night"), example.hq.spike.AlertsSilenced.held(items))
    }
}
