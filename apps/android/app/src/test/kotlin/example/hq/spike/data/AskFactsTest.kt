package example.hq.spike.data

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class AskFactsTest {
    private val full = """
        {"ask":{
          "ask_id":"ask-1","title":"Next for the launcher","context":"Helpers finished 019 and 022.","urgency":"today","risk":"R0","confidence":0.8,
          "status":"pending","snoozed_until":null,
          "questions":[{"id":"next","header":"Next step","question":"What next?","multi":false,"options":[
            {"id":"a","label":"Start 023","recommended":true,"consequence":"Starts 2 helpers"},
            {"id":"b","label":"Review 019 first"},
            {"id":"c","label":"Stop here","description":"Parks it"}]}],
          "quick":{"question_id":"next","options":[{"id":"a","label":"Start 023"},{"id":"b","label":"Review 019 first"},{"id":"c","label":"Stop here"}]}
        }}
    """.trimIndent()

    @Test fun readsTheWholeAsk() {
        val a = AskFacts.parse(JSONObject(full))!!
        assertEquals("ask-1", a.askId)
        assertEquals("R0", a.risk)
        assertEquals(0.8, a.confidence!!, 0.0001)
        assertEquals("Helpers finished 019 and 022.", a.context)
        val q = a.questions.single()
        assertEquals(listOf("a", "b", "c"), q.options.map { it.id })
        assertTrue(q.options[0].recommended)
        assertEquals("Starts 2 helpers", q.options[0].consequence)
        assertEquals("Parks it", q.options[2].description)
        assertTrue(a.open)
    }

    @Test fun theQuickAnswerKeepsOnlyTheTopTwo() {
        val quick = AskFacts.parse(JSONObject(full))!!.quick!!
        assertEquals("next", quick.questionId)
        assertEquals(listOf("a", "b"), quick.options.map { it.id })
    }

    @Test fun anItemWithoutAnAskIsNotOne() {
        assertNull(AskFacts.parse(null))
        assertNull(AskFacts.parse(JSONObject("{}")))
    }

    @Test fun anUnreadableAskIsIgnoredRatherThanHalfShown() {
        assertNull(AskFacts.parse(JSONObject("""{"ask":{"title":"x","questions":[]}}""")))
        assertNull(AskFacts.parse(JSONObject("""{"ask":{"ask_id":"a","questions":[]}}""")))
        // A question with no option is dropped; with none left there is nothing to ask.
        assertNull(AskFacts.parse(JSONObject("""{"ask":{"ask_id":"a","questions":[{"id":"q","question":"?","options":[]}]}}""")))
        val kept = AskFacts.parse(JSONObject("""{"ask":{"ask_id":"a","questions":[{"id":"q","question":"?","options":[]},{"id":"r","question":"ok","options":[{"id":"x","label":"X"}]}]}}"""))
        assertEquals(listOf("r"), kept!!.questions.map { it.id })
    }

    @Test fun anUnknownRiskIsTreatedAsMediumNotLow() {
        val a = AskFacts.parse(JSONObject("""{"ask":{"ask_id":"a","risk":"low","questions":[{"id":"q","question":"?","options":[{"id":"x","label":"X"}]}]}}"""))!!
        assertEquals("R1", a.risk)
    }

    @Test fun answeredDeclinedAndExpiredAreNotOpenButPutOffIs() {
        fun open(status: String) = AskFacts.parse(JSONObject("""{"ask":{"ask_id":"a","status":"$status","questions":[{"id":"q","question":"?","options":[{"id":"x","label":"X"}]}]}}"""))!!.open
        assertFalse(open("answered"))
        assertFalse(open("declined"))
        assertFalse(open("expired"))
        assertTrue(open("snoozed"))
        assertTrue(open("parked"))
        assertNotNull(AskFacts.parse(JSONObject(full)))
    }

    @Test fun aRaisingTryNumberIsReadFromTheNudgeField() {
        val a = AskFacts.parse(JSONObject(full.replace("\"status\":\"pending\"", "\"status\":\"pending\",\"nudge\":{\"try\":3,\"last\":true}")))!!
        assertEquals(3, a.nudgeTry)
        assertTrue(a.nudgeLast)
    }

    @Test fun noNudgeFieldMeansTheFirstTry() {
        val a = AskFacts.parse(JSONObject(full))!!
        assertNull(a.nudgeTry)
        assertFalse(a.nudgeLast)
    }
}
