package example.hq.spike.talk

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** The loudness of a frame says what it is: 0 is quiet, 0.2 a noise that is taken for speech, and from 0.5 the word numbered in [said]. */
class TalkTurnsTest {
    private val said = listOf("which", "pump", "is", "cheaper?", "and", "goodbye")
    private val noise = 0.2f
    private val ms = TalkTiming.FRAME * 1000L / TalkTiming.RATE

    private inner class Script : TalkEars {
        private var words = ArrayList<String>()
        private var last = 0f
        override fun hear(sound: FloatArray): String {
            for (x in sound) {
                if (x >= 0.5f && x != last) words += said[Math.round(x * 100) - 50]
                last = x
            }
            // As the phone's recogniser does, it is a word behind until the stretch is closed.
            return words.dropLast(1).joinToString(" ")
        }
        override fun finish() = words.joinToString(" ")
        override fun fresh() { words = ArrayList(); last = 0f }
    }

    private val turns = TalkTurns(Script(), object : SpeechDetector {
        override fun chance(frame: FloatArray) = if (frame.last() > 0f) 0.9f else 0.02f
        override fun fresh() = Unit
    })
    private var now = 0L

    private fun play(level: Float, forMs: Long): List<Turned> = (0 until (forMs + ms - 1) / ms).flatMap {
        now += ms
        turns.frame(FloatArray(TalkTiming.FRAME) { level }, now)
    }
    private fun quiet(forMs: Long) = play(0f, forMs)
    private fun say(vararg words: String) = words.flatMap { play((50 + said.indexOf(it)) / 100f, 160) }
    private fun List<Turned>.heard() = filterIsInstance<Turned.Heard>().map { it.text }

    @Test fun aQuestionIsOverAfterAShortQuiet() {
        val out = say("which", "pump", "is", "cheaper?")
        val end = now
        val then = quiet(400)
        assertTrue(out.any { it is Turned.Partial })
        assertEquals(listOf("which pump is cheaper?"), then.heard())
        val heard = then.filterIsInstance<Turned.Heard>().single()
        assertEquals(1L, heard.turn)
        assertEquals("the wait is counted from the last word", end, heard.endedMs)
    }

    @Test fun wordsThatCouldGoOnWaitLongerAndAnOpenEndLongest() {
        say("pump")
        assertTrue(quiet(600).heard().isEmpty())
        assertEquals(listOf("pump"), quiet(300).heard())
        turns.hqIsDone()
        say("pump", "and")
        assertTrue(quiet(1_500).heard().isEmpty())
        say("goodbye")
        assertEquals("the first half is kept", listOf("pump and goodbye"), quiet(900).heard())
    }

    @Test fun somebodyWhoThinksAloudGetsLongerAfterEverySentence() {
        turns.patient = true
        say("which", "pump", "is", "cheaper?")
        assertTrue("it may not be all", quiet(850).heard().isEmpty())
        say("goodbye")
        assertTrue(quiet(1_400).heard().isEmpty())
        assertEquals(listOf("which pump is cheaper? goodbye"), quiet(400).heard())
    }

    @Test fun goingOnBeforeAnAnswerIsHeardJoinsTheWords() {
        say("pump")
        assertEquals(listOf("pump"), quiet(900).heard())
        val more = say("goodbye")
        assertTrue(Turned.Resumed(1) in more)
        val again = quiet(900).filterIsInstance<Turned.Heard>().single()
        assertEquals(2L to "pump goodbye", again.turn to again.text)
    }

    @Test fun onASpeakerHqIsNotHeardByItself() {
        say("pump"); quiet(900)
        turns.hqSounds()
        assertTrue(say("which", "pump").isEmpty())
        assertFalse(turns.free)
        turns.hqIsDone()
        assertTrue(turns.free)
        assertTrue("nothing of it is left over", quiet(2_000).isEmpty())
    }

    @Test fun withEarbudsWordsCutInAndACoughDoesNot() {
        turns.hearsItself = false
        say("pump"); quiet(900)
        turns.hqSounds()
        assertEquals(listOf(Turned.Hold), play(noise, 160))
        assertEquals(listOf(Turned.Release), quiet(400))
        val out = say("which", "pump") + quiet(400)
        assertEquals(listOf(Turned.Hold, Turned.CutIn), out.filter { it is Turned.Hold || it is Turned.CutIn })
        assertEquals(listOf("which pump"), quiet(900).heard())
    }

    @Test fun aClickIsNotSpeechAndNoiseIsNotATurn() {
        assertTrue(play(noise, 32).isEmpty())
        quiet(100)
        assertTrue((play(noise, 400) + quiet(2_500)).isEmpty())
        assertTrue(turns.free)
    }

    @Test fun mutingForgetsHalfATurn() {
        say("pump")
        turns.forget()
        assertTrue(quiet(2_500).heard().isEmpty())
    }
}
