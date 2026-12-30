package example.hq.spike.talk

import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class TalkSessionTest {
    private val sent = CopyOnWriteArrayList<String>()
    private lateinit var hq: TalkCallee
    private var closed = 0
    private var later: (() -> Unit)? = null
    private var trouble: TalkTrouble? = null
    private val waits = ArrayList<Long>()
    @Volatile private var opened = false
    private val stopped = CountDownLatch(1)
    private lateinit var tell: (TalkEvent) -> Unit

    private val phone = object : TalkPhone {
        override fun run(on: () -> Boolean, begin: () -> Boolean, engine: (TalkEngine) -> Unit, tell: (TalkEvent) -> Unit) {
            this@TalkSessionTest.tell = tell
            try {
                trouble?.let { throw TalkFailed(it) }
                if (!begin()) return
                opened = true
                tell(TalkEvent.Ready(false))
                while (on()) Thread.sleep(2)
            } finally {
                stopped.countDown()
            }
        }
    }
    private val talk = TalkSession(phone, { callee -> hq = callee; object : TalkCall { override fun send(line: String) { sent += line }; override fun close() { closed++ } } }, { waits += it.total }, { _, work -> later = work })
    private val s get() = talk.state.value

    private fun until(what: () -> Boolean) { val end = System.nanoTime() + 5_000_000_000; while (!what()) { check(System.nanoTime() < end) { "$s $sent" }; Thread.sleep(2) } }
    private fun begun() {
        talk.begin()
        assertEquals(TalkPhase.Opening, s.phase)
        hq.line("""{"on":"t1"}""")
        until { sent.isNotEmpty() }
        hq.line("""{"show":"ready","microphone":"phone","speaker":"phone","earbuds":false}""")
    }

    @Test fun theMicrophoneOpensOnlyOnceHqHasTakenTheCall() {
        talk.begin()
        Thread.sleep(150)
        assertFalse(opened)
        hq.line("""{"on":"t1"}""")
        until { opened }
        until { sent.isNotEmpty() }
        assertEquals("ready", JSONObject(sent.first()).getString("event"))
    }

    @Test fun wordsShowAndWaitsAreKeptAndLoudnessStaysHere() {
        begun()
        hq.line("""{"show":"partial","text":"what time"}""")
        assertEquals("what time", s.partial)
        hq.line("""{"show":"line","n":1,"who":"owner","text":"What time is it?"}""")
        hq.line("""{"show":"state","state":"speaking"}""")
        hq.line("""{"show":"saying","text":"It is"}""")
        hq.line("""{"show":"saying","text":"ten."}""")
        assertEquals("It is ten.", s.saying)
        hq.line("""{"show":"line","n":2,"who":"hq","text":"It is ten."}""")
        assertEquals(listOf(TalkSaid(true, "What time is it?"), TalkSaid(false, "It is ten.")), s.lines)
        assertEquals("", s.saying)
        hq.line("""{"show":"state","state":"listening"}""")
        val before = sent.size
        tell(TalkEvent.Level(40))
        assertEquals(40, s.level)
        tell(TalkEvent.Sounding(1, TalkWaits(300, 20, 400, 200)))
        assertEquals(listOf(920L), waits)
        assertEquals("only the second went to HQ", before + 1, sent.size)
        hq.line("""{"show":"handed","job":{"id":"1","words":"compare the quotes"}}""")
        hq.line("""{"show":"news","job":"1","came":"needs_tap"}""")
        assertEquals("needs_tap", s.jobs.single().came)
        hq.line("""{"show":"handed","job":{"id":"2","words":"send the invoice"}}""")
        hq.line("""{"show":"dropped","job":"2"}""")
        assertEquals("needs_tap", s.jobs.single().came)
        val old = """{"id":"val_1","title":"Delete a note","about":"Old list","question":null,"declines":true,"new":false}"""
        val asks = """{"id":"val_2","title":"A question to answer","question":{"text":"Which day?","options":[{"id":"a","label":"Thursday"},{"id":"b","label":"Friday"}]},"declines":true,"new":true}"""
        hq.line("""{"show":"waiting","cards":[$asks,$old],"named":[]}""")
        assertEquals(listOf("val_2"), s.cards.map { it.id })
        assertEquals(listOf("a" to "Thursday", "b" to "Friday"), s.cards.single().options)
        assertEquals(1, s.older)
        hq.line("""{"show":"waiting","cards":[$asks,$old],"named":["val_1"]}""")
        assertEquals("the one HQ named comes first", listOf("val_1", "val_2"), s.cards.map { it.id })
        assertEquals(null, s.cards.first().question)
        hq.line("""{"show":"waiting","cards":[],"named":[]}""")
        assertTrue(s.cards.isEmpty())
        hq.line("""{"show":"something new"}""")
        hq.line("not json")
        assertEquals(TalkPhase.On, s.phase)
    }

    @Test fun endingClosesTheMicrophoneAtOnceAndThenHqSaves() {
        begun()
        talk.end()
        assertEquals(TalkPhase.Closing, s.phase)
        assertTrue(stopped.await(2, TimeUnit.SECONDS))
        assertTrue(sent.any { JSONObject(it).optString("act") == "end" })
        hq.line("""{"show":"ended","how":{"how":"saved"}}""")
        assertEquals(TalkPhase.Over to "saved", s.phase to s.how)
        assertEquals(1, closed)
        hq.lost(0)
        later!!()
        assertEquals("nothing later changes it", "saved", s.how)
        talk.begin()
        assertEquals(TalkPhase.Opening, s.phase)
    }

    @Test fun aGoodbyeClosesTheMicrophoneBeforeTheSummary() {
        begun()
        hq.line("""{"do":"end"}""")
        assertTrue(stopped.await(2, TimeUnit.SECONDS))
        hq.line("""{"show":"closing"}""")
        assertEquals(TalkPhase.Closing, s.phase)
    }

    @Test fun whyThereIsNoTalkIsTold() {
        talk.begin(); hq.line("""{"no":"no_lender"}""")
        assertEquals("no:no_lender", s.how)
        talk.begin(); hq.lost(404)
        assertEquals("no:old_hq", s.how)
        talk.begin(); hq.lost(0)
        assertEquals("no:no_hq", s.how)
        assertFalse(opened)
        talk.begin(); talk.end()
        assertEquals("nothing", s.how)
    }

    @Test fun aLineThatBreaksLeavesTheWordsWithHq() {
        begun()
        hq.lost(0)
        assertEquals("broke_off", s.how)
        assertFalse(talk.live)
    }

    @Test fun aPhoneThatCannotHearSaysSo() {
        trouble = TalkTrouble.Parts
        talk.begin()
        until { s.phase == TalkPhase.Over }
        assertEquals("failed" to "parts", s.how to s.why)
        assertNull(s.id)
    }
}
