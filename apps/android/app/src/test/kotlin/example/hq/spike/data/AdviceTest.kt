package example.hq.spike.data

import example.hq.spike.ui.chat.ChatReducer
import example.hq.spike.ui.chat.ChatUiState
import example.hq.spike.ui.chat.LiveReply
import example.hq.spike.ui.chat.Speaker
import example.hq.spike.ui.chat.UiMessage
import example.hq.spike.ui.chat.seconds
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class AdviceTest {
    private val start = """{"type":"advisor_start","thread_id":"t1","call_id":"c1","advisor":"gpt-6.1-terra","family":"openai","lens":"risk"}"""
    private val end = """{"type":"advisor_end","thread_id":"t1","call_id":"c1","advisor":"gpt-6.1-terra","family":"openai","lens":"risk","verdict":"rethink","headline":"Wrong layer","points":["a","b"],"blind_spots":["x"],"duration_ms":1250}"""

    @Test
    fun anAdvisorStartFrameIsParsed() {
        val e = ChatEvent.parse(start) as ChatEvent.AdvisorStarted
        assertEquals("t1", e.threadId)
        assertEquals(AdviceRunning("c1", "gpt-6.1-terra", "openai", "risk"), e.running)
    }

    @Test
    fun anAdvisorEndFrameIsParsedWithEveryField() {
        val e = ChatEvent.parse(end) as ChatEvent.AdvisorFinished
        assertEquals(Advice("c1", "gpt-6.1-terra", "openai", "risk", AdviceVerdict.Rethink, "Wrong layer", listOf("a", "b"), listOf("x"), 1250), e.advice)
    }

    @Test
    fun framesWithoutACallIdAreIgnoredAndAnUnknownVerdictReadsAsConcerns() {
        assertNull(ChatEvent.parse("""{"type":"advisor_start","thread_id":"t1"}"""))
        assertNull(ChatEvent.parse("""{"type":"advisor_end","thread_id":"t1"}"""))
        assertEquals(AdviceVerdict.LooksSolid, AdviceVerdict.of("looks_solid"))
        assertEquals(AdviceVerdict.Concerns, AdviceVerdict.of("something_new"))
        assertEquals(AdviceVerdict.Concerns, AdviceVerdict.of(null))
    }

    @Test
    fun theIndicatorShowsFromStartUntilEndAndTheAdviceStaysForTheReply() {
        val s0 = ChatUiState(threadId = "t1", live = LiveReply(text = "Working"))
        val s1 = ChatReducer.apply(s0, ChatEvent.parse(start)!!, emptySet())
        assertEquals(listOf("c1"), s1.live!!.advising.map { it.callId })
        val s2 = ChatReducer.apply(s1, ChatEvent.parse(end)!!, emptySet())
        assertTrue(s2.live!!.advising.isEmpty())
        assertEquals(listOf("c1"), s2.live!!.advice.map { it.callId })
        assertEquals("Working", s2.live!!.text)
    }

    @Test
    fun aRepeatedEndFrameReplacesTheAdviceInsteadOfAddingASecond() {
        val s = listOf(start, end, end).fold(ChatUiState(threadId = "t1", live = LiveReply())) { acc, f -> ChatReducer.apply(acc, ChatEvent.parse(f)!!, emptySet()) }
        assertEquals(1, s.live!!.advice.size)
    }

    @Test
    fun anotherThreadsAdvisorFramesAreNotShownHere() {
        val other = start.replace("\"t1\"", "\"t2\"")
        val s = ChatUiState(threadId = "t1", live = LiveReply())
        assertEquals(s, ChatReducer.apply(s, ChatEvent.parse(other)!!, emptySet()))
    }

    @Test
    fun theFinishedReplyKeepsItsAdvice() {
        val live = listOf(start, end).fold(ChatUiState(threadId = "t1", live = LiveReply(text = "Done"))) { acc, f -> ChatReducer.apply(acc, ChatEvent.parse(f)!!, emptySet()) }
        val out = ChatReducer.apply(live, ChatEvent.TurnEnd("t1", "r1", false), emptySet())
        assertEquals(listOf("c1"), out.messages.single { it.speaker == Speaker.Reply }.advice.map { it.callId })
        assertNull(out.live)
    }

    @Test
    fun aSavedReplyIsHydratedFromMetaAdvice() {
        val m = StoredMessage.from(JSONObject("""{"message_id":"r1","thread_id":"t1","role":"assistant","content":"ok","created_at":"x",
            "meta":{"advice":[{"call_id":"c1","advisor":"gpt-6.1-terra","family":"openai","lens":"risk","verdict":"looks_solid","headline":"Fine","points":["p"],"blind_spots":[],"duration_ms":9},{"advisor":"no call id"}]}}"""))
        assertEquals(1, m.advice.size)
        assertEquals(AdviceVerdict.LooksSolid, m.advice[0].verdict)
        assertEquals(listOf("p"), m.advice[0].points)
        assertTrue(m.advice[0].blindSpots.isEmpty())
        val ui = UiMessage.saved(m.id, Speaker.Reply, m.content, advice = m.advice)
        assertEquals(m.advice, ui.advice)
    }

    @Test
    fun aReplyWithNoAdviceHasNone() {
        val m = StoredMessage.from(JSONObject("""{"message_id":"r1","thread_id":"t1","role":"assistant","content":"ok","created_at":"x","meta":{}}"""))
        assertTrue(m.advice.isEmpty())
    }

    @Test
    fun secondsAreShownToOneDecimal() {
        assertEquals("1.3", seconds(1250))
        assertEquals("0.0", seconds(0))
    }

    @Test
    fun jsonNullFieldsReadAsEmptyNotTheWordNull() {
        val a = Advice.from(JSONObject("""{"call_id":"c1","advisor":null,"family":null,"lens":null,"headline":null,"verdict":null,"points":[null,"p"," "],"blind_spots":[null]}"""))!!
        assertEquals("", a.advisor)
        assertEquals("", a.family)
        assertEquals("", a.lens)
        assertEquals("", a.headline)
        assertEquals(AdviceVerdict.Concerns, a.verdict)
        assertEquals(listOf("p"), a.points)
        assertTrue(a.blindSpots.isEmpty())
        val e = ChatEvent.parse("""{"type":"advisor_start","thread_id":"t1","call_id":"c1","advisor":null,"family":null,"lens":null}""") as ChatEvent.AdvisorStarted
        assertEquals(AdviceRunning("c1", "", "", ""), e.running)
    }

    @Test
    fun emptyOrNullCallIdIsRejected() {
        assertNull(ChatEvent.parse("""{"type":"advisor_start","thread_id":"t1","call_id":"","advisor":"a"}"""))
        assertNull(ChatEvent.parse("""{"type":"advisor_start","thread_id":"t1","call_id":null,"advisor":"a"}"""))
        assertNull(ChatEvent.parse("""{"type":"advisor_end","thread_id":"t1","call_id":null}"""))
        assertNull(Advice.from(JSONObject("""{"call_id":""}""")))
        assertNull(Advice.from(JSONObject("""{"call_id":null}""")))
    }

    @Test
    fun aRepeatedEndForAnEarlierCallKeepsItsPosition() {
        val end2 = end.replace("\"c1\"", "\"c2\"")
        val s = listOf(end, end2, end).fold(ChatUiState(threadId = "t1", live = LiveReply())) { acc, f -> ChatReducer.apply(acc, ChatEvent.parse(f)!!, emptySet()) }
        assertEquals(listOf("c1", "c2"), s.live!!.advice.map { it.callId })
    }

    @Test
    fun noAdvisorRunningMeansNothingToShow() {
        // AdviceRunningLine returns early on an empty list; the reducer's empty state is what feeds it.
        assertTrue(LiveReply().advising.isEmpty())
    }
}
