package example.hq.spike.talk

import java.util.concurrent.CopyOnWriteArrayList
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class TalkEngineTest {
    private var now = 10_000L
    private val told = CopyOnWriteArrayList<TalkEvent>()
    private val ears = object : TalkEars {
        private var heard = false
        override fun hear(sound: FloatArray): String { if (sound.any { it > 0.4f }) heard = true; return if (heard) "what time is it?" else "" }
        override fun finish() = hear(FloatArray(0))
        override fun fresh() { heard = false }
    }
    private val detector = object : SpeechDetector {
        override fun chance(frame: FloatArray) = if (frame.last() > 0.4f) 1f else 0f
        override fun fresh() = Unit
    }
    /** One second of sound for every line. */
    private val voice = object : TalkVoice {
        override val rate = 1_000
        override fun say(text: String, wanted: () -> Boolean, take: (FloatArray) -> Boolean) {
            if (text == "broken") throw IllegalStateException()
            repeat(10) { take(FloatArray(rate / 10) { 0.3f }) }
        }
    }
    private val engine = TalkEngine(TalkTurns(ears, detector), voice, clock = { now }, tell = { if (it !is TalkEvent.Level) told += it })

    @After fun close() { assertTrue(engine.close()) }

    private fun hear(level: Float, ms: Long) = repeat((ms / 32).toInt()) { now += 32; assertTrue(engine.sound(FloatArray(TalkTiming.FRAME) { level })) }
    private fun ask() { hear(0.5f, 320); hear(0.001f, 420) }
    private fun play(ms: Int, ahead: Long = 0): FloatArray = FloatArray(ms).also { engine.fill(it, ahead); now += ms }
    /** The voice works on its own thread. */
    private fun until(what: () -> Boolean) { val end = System.nanoTime() + 5_000_000_000; while (!what()) { check(System.nanoTime() < end) { "never: $told" }; Thread.sleep(5) } }
    private fun say(reply: Long, text: String = "Ten.") { engine.command(TalkCommand.Say(reply, text, text)); engine.command(TalkCommand.Said(reply)) }
    private fun sounding() = until { play(10); told.any { it is TalkEvent.Sounding } }

    @Test fun aQuestionIsAnsweredAndTheWaitIsAddedUp() {
        ask()
        assertEquals(TalkEvent.Heard(1, "what time is it?"), told.last())
        now += 500
        say(1)
        sounding()
        val waits = told.filterIsInstance<TalkEvent.Sounding>().single().waits!!
        assertTrue("$waits", waits.turn in 300..420)
        // The frames that came after the turn was over count too.
        assertTrue("$waits", waits.think in 500..600)
        until { play(100); TalkEvent.Spoken(1) in told }
    }

    @Test fun onASpeakerNothingIsHeardWhileHqTalksOrJustAfter() {
        ask(); say(1); sounding()
        told.clear()
        hear(0.5f, 320)
        assertTrue(told.isEmpty())
        until { play(100); TalkEvent.Spoken(1) in told }
        told.clear()
        // The end of HQ's own voice, still in the room.
        hear(0.5f, 192); hear(0f, 64); hear(0f, 2_000)
        assertTrue("$told", told.isEmpty())
    }

    @Test fun withEarbudsThePersonCutsIn() {
        engine.earbuds(true)
        ask()
        engine.command(TalkCommand.Say(1, "Ten.", "Ten."))
        engine.command(TalkCommand.Say(1, "And more.", "And more."))
        sounding()
        hear(0.5f, 320)
        assertEquals(TalkEvent.CutIn(1, "Ten."), told.filterIsInstance<TalkEvent.CutIn>().single())
        assertTrue("and it is quiet at once", play(50).all { it == 0f })
    }

    @Test fun anAnswerToATurnThatWentOnIsNotSaid() {
        ask()
        hear(0.5f, 320)
        assertTrue(TalkEvent.Resumed(1) in told)
        say(1)
        Thread.sleep(50)
        assertTrue(play(200).all { it == 0f })
        hear(0.001f, 420)
        assertEquals(2L, (told.last() as TalkEvent.Heard).turn)
    }

    @Test fun whatHqBringsUpWaitsForThePerson() {
        val own = TalkWire.OWN_REPLIES_FROM
        hear(0.5f, 320)
        say(own)
        assertEquals(TalkEvent.NotNow(own), told.last())
        hear(0.001f, 420); say(1); sounding(); until { play(100); TalkEvent.Spoken(1) in told }
        told.clear()
        say(own + 1)
        sounding()
        assertNull("nobody waited for it", told.filterIsInstance<TalkEvent.Sounding>().single().waits)
    }

    @Test fun hushMuteAndABrokenVoice() {
        ask(); say(1); sounding()
        engine.command(TalkCommand.Hush)
        assertTrue(play(50).all { it == 0f })
        engine.command(TalkCommand.Mute(true))
        told.clear()
        now += 1_000
        ask()
        assertTrue(told.isEmpty())
        engine.command(TalkCommand.Mute(false))
        ask()
        say(2, "broken")
        until { told.any { it is TalkEvent.Failed && it.why == TalkTrouble.Voice } }
    }

    @Test fun aMicrophoneThatGivesNothingIsNotAllowedToListen() {
        assertTrue(engine.sound(FloatArray(TalkTiming.FRAME)))
        now += 5_000
        assertFalse(engine.sound(FloatArray(TalkTiming.FRAME)))
    }
}
