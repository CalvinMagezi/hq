package example.hq.spike.talk

import java.io.DataOutputStream
import java.io.PipedInputStream
import java.io.PipedOutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.CopyOnWriteArrayList
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

/** The conversation with `hq speak`, with a stand-in that makes ten pieces of a tenth of a second for each line. */
class PhononVoiceTest {
    private var now = 0L
    private val asked = CopyOnWriteArrayList<JSONObject>()
    private var closed = false

    private fun frame(kind: Int, line: Int, body: ByteArray): ByteArray =
        ByteBuffer.allocate(9 + body.size).order(ByteOrder.LITTLE_ENDIAN).put(kind.toByte()).putInt(line).putInt(body.size).put(body).array()

    /** Each piece takes [tookMs] of the clock to make. Under a rate of 1,000 a sample is a millisecond. */
    private fun speaker(tookMs: Long = 50): Speaker {
        val out = PipedOutputStream()
        val says = PipedInputStream(out, 1_000_000)
        val typed = PipedOutputStream()
        val lines = PipedInputStream(typed, 100_000).bufferedReader()
        Thread {
            val to = DataOutputStream(out)
            to.write(frame(0, 0, ByteBuffer.allocate(4).order(ByteOrder.LITTLE_ENDIAN).putInt(1_000).array()))
            while (true) {
                val line = JSONObject(lines.readLine() ?: break).also { asked += it }
                if (line.has("hush")) continue
                val n = line.getInt("say")
                if (line.getString("text") == "end") break
                if (line.getString("text") == "broken") to.write(frame(3, n, "no such word".toByteArray())) else {
                    // One that belongs to nobody any more.
                    to.write(frame(1, n - 1, ByteArray(200) { 1 }))
                    repeat(10) {
                        now += tookMs
                        to.write(frame(1, n, ByteBuffer.allocate(200).order(ByteOrder.LITTLE_ENDIAN).apply { repeat(100) { putShort(16_384) } }.array()))
                    }
                    to.write(frame(2, n, ByteArray(0)))
                }
                to.flush()
            }
            out.close()
        }.apply { isDaemon = true }.start()
        return Speaker(says, typed) { closed = true }
    }

    private fun voice(pace: Double = 2.0, tookMs: Long = 50) = PhononVoice(speaker(tookMs), pace) { now }

    private fun said(voice: PhononVoice, text: String, wanted: () -> Boolean = { true }): List<FloatArray> = ArrayList<FloatArray>().also { all -> voice.say(text, wanted) { all += it; true } }

    @Test fun aLineComesPieceByPieceAndOnlyItsOwnSound() {
        val voice = voice()
        assertEquals(1_000, voice.rate)
        val sound = said(voice, "Good \"morning\".\nYou too.")
        assertEquals(10, sound.size)
        assertTrue(sound.all { piece -> piece.size == 100 && piece.all { it in 0.49f..0.51f } })
        assertEquals("Good \"morning\".\nYou too.", asked.single().getString("text"))
    }

    @Test fun aLineNobodyWantsIsHushedAndTheNextOneIsSaid() {
        val voice = voice()
        val all = ArrayList<FloatArray>()
        voice.say("a long story", { true }) { all += it; all.size < 3 }
        assertEquals(3, all.size)
        assertEquals(10, said(voice, "yes").size)
        assertEquals(1, asked.count { it.has("hush") })
        assertEquals(emptyList<FloatArray>(), said(voice, "never mind") { false })
    }

    @Test fun aLineThatFailsIsSaidSoAndAProgramThatEndedToo() {
        val voice = voice()
        assertThrows(PhononVoice.Broke::class.java) { said(voice, "broken") }
        assertEquals("the next one is said all the same", 10, said(voice, "yes").size)
        assertThrows(PhononVoice.Broke::class.java) { said(voice, "end") }
        voice.close()
        assertTrue(closed)
    }

    @Test fun thePaceIsMeasuredOnceAndThenFollowed() {
        assertEquals("a second of speech in 500 ms", 2.0, voice(pace = 0.0).pace, 0.01)
        assertEquals("a slow one gets a second try", 2, asked.also { it.clear(); voice(pace = 0.0, tookMs = 200) }.size)
        val voice = voice(pace = 2.0, tookMs = 200)
        said(voice, "It got busy.")
        assertEquals(1.55, voice.pace, 0.01)
    }

    @Test fun aSlowPhoneBeginsLater() {
        val line = "The garage closes at six, and the parts are in on Monday."
        assertEquals(160, TalkLead.ms(line, 3.0))
        assertEquals(160, TalkLead.ms("Yes.", 0.5))
        val slow = TalkLead.ms(line, 0.8)
        // What is made while it plays covers the rest of the line.
        val long = line.length * 65L
        assertTrue("$slow of $long", slow + 0.8 * (long - slow) >= long * 0.8 && slow < long / 2)
    }

    @Test fun theSpeakerWaitsForTheVoiceInTheMiddleOfALine() {
        val playing = TalkPlaying()
        val notes = ArrayList<TalkPlaying.Note>()
        fun play(n: Int) = FloatArray(n).also { playing.fill(it, notes::add) }.count { it != 0f }
        playing.add(1, "Ten past four.")
        assertEquals("nothing is heard before there is sound", 0, play(10))
        assertEquals(emptyList<Any>(), notes)
        playing.more(FloatArray(15) { 1f })
        assertEquals(10, play(10))
        assertEquals(5, play(10))
        playing.more(FloatArray(5) { 1f })
        playing.more(FloatArray(5) { 1f })
        assertEquals(10, play(20))
        playing.whole()
        playing.end(1)
        play(10)
        assertEquals(listOf(TalkPlaying.Note.First(1, 0), TalkPlaying.Note.Done(1)), notes)
        playing.add(2, "And more.")
        playing.more(FloatArray(5) { 1f })
        playing.more(FloatArray(5) { 1f })
        play(7)
        assertEquals("a line in pieces is one line", "And more.", playing.clear())
    }
}
