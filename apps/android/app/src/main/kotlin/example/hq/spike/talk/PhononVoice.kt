package example.hq.spike.talk

import java.io.Closeable
import java.io.EOFException
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import org.json.JSONObject

/** How far ahead of the ear a voice has to be when it begins, so that it does not run dry in the middle of a line. */
object TalkLead {
    /** Slower than this, the wait before a line is longer than the older voice takes to make all of it. */
    const val ENOUGH = 0.75
    /** Always kept back: a busy phone stops for a moment. */
    private const val LEAST_MS = 160L
    /** The part of its usual pace that a line can count on. */
    private const val SURE = 0.8
    private const val MS_A_LETTER = 65L

    /** Milliseconds of [text] to have before the first is heard, for a voice that makes [pace] seconds of speech in a second. */
    fun ms(text: String, pace: Double): Long = maxOf(LEAST_MS, (text.length * MS_A_LETTER * (1 - SURE * pace)).toLong())
}

/** The program that makes the sound (`hq speak`): what it says, what it hears, and how to end it. */
class Speaker(val says: InputStream, val hears: OutputStream, private val end: () -> Unit) : Closeable {
    override fun close() {
        runCatching { hears.close() }
        end()
    }
}

/**
 * Phonon, HQ's voice, with the voice the owner picked. It speaks a tenth of a second at a time, so a line is heard while the rest of
 * it is made. The work is done by a program of its own (`crates/hq-phonon`), which reads lines and answers in frames.
 *
 * [pace] is how many seconds of speech it makes in a second here. Of 0, it is measured first.
 */
class PhononVoice(private val speaker: Speaker, pace: Double = 0.0, private val clock: () -> Long) : TalkVoice {
    /** The program ended, or it could not say a line. */
    class Broke(why: String, cause: Throwable? = null) : IllegalStateException(why, cause)

    private class Frame(val kind: Int, val line: Int, val body: ByteBuffer)

    private val says = speaker.says.buffered()
    private var line = 0
    override val rate: Int

    /** To be kept for the next talk: it follows what the phone manages while a talk goes on. */
    @Volatile var pace = pace
        private set

    init {
        try {
            val ready = read()
            if (ready.kind != READY) throw Broke("it did not begin")
            rate = ready.body.int
            if (pace <= 0) this.pace = measured()
        } catch (e: Broke) {
            speaker.close()
            throw e
        }
    }

    /** The better of two tries when the first is slow: something else may have had the phone for a moment. */
    private fun measured(): Double = tried().let { if (it < TalkLead.ENOUGH) maxOf(it, tried()) else it }

    private fun tried(): Double {
        val from = clock()
        var made = 0L
        make(MEASURE) { made += it.size; true }
        return pace(made, clock() - from)
    }

    private fun pace(samples: Long, ms: Long) = samples * 1000.0 / rate / maxOf(1, ms)

    override fun say(text: String, wanted: () -> Boolean, take: (FloatArray) -> Boolean) {
        val lead = TalkLead.ms(text, pace) * rate / 1000
        val from = clock()
        val held = ArrayList<FloatArray>()
        var made = 0L
        var heard = false
        val whole = make(text) { sound ->
            made += sound.size
            when {
                !wanted() -> false
                heard -> take(sound)
                else -> {
                    held += sound
                    heard = made >= lead
                    !heard || held.all(take)
                }
            }
        }
        if (!whole || !wanted()) return
        if (!heard) held.all(take)
        if (made >= rate) pace += (pace(made, clock() - from) - pace) * NEWS
    }

    /** Has [text] said and gives its sound to [take]. False when [take] did not want all of it. */
    private fun make(text: String, take: (FloatArray) -> Boolean): Boolean {
        line += 1
        write(JSONObject().put("say", line).put("text", text))
        var wanted = true
        while (true) {
            val frame = read()
            if (frame.line != line) continue
            when (frame.kind) {
                SOUND -> if (wanted && !take(sound(frame.body))) {
                    wanted = false
                    write(JSONObject().put("hush", line))
                }
                OVER -> return wanted
                else -> throw Broke(Charsets.UTF_8.decode(frame.body).toString())
            }
        }
    }

    private fun sound(body: ByteBuffer): FloatArray = FloatArray(body.remaining() / 2) { body.short / PCM_SCALE }

    private fun write(asked: JSONObject) = try {
        speaker.hears.write("$asked\n".toByteArray())
        speaker.hears.flush()
    } catch (e: IOException) {
        throw Broke("it is gone", e)
    }

    private fun read(): Frame = try {
        val head = bytes(HEAD)
        val kind = head.get().toInt()
        val line = head.int
        val size = head.int
        if (size !in 0..MOST) throw Broke("it sent something else")
        Frame(kind, line, bytes(size))
    } catch (e: IOException) {
        throw Broke("it is gone", e)
    }

    private fun bytes(n: Int): ByteBuffer {
        val all = ByteArray(n)
        var at = 0
        while (at < n) {
            val got = says.read(all, at, n - at)
            if (got < 0) throw EOFException()
            at += got
        }
        return ByteBuffer.wrap(all).order(ByteOrder.LITTLE_ENDIAN)
    }

    /** Any time, also while a line is being made: that line then breaks off. */
    override fun close() = speaker.close()

    companion object {
        /** The two fast cores of a budget phone. A guess to check on a phone. */
        const val THREADS = 2
        private const val MEASURE = "I looked at your notes from last week."
        /** How much one line changes what is known of the pace. */
        private const val NEWS = 0.3
        private const val PCM_SCALE = 32_767f
        private const val HEAD = 9
        /** No frame is near this: a tenth of a second is under 5,000 bytes. */
        private const val MOST = 1_000_000
        private const val READY = 0
        private const val SOUND = 1
        private const val OVER = 2

        /** Starts [program] with the model in [dir]. It gets nothing of the app's but the two files' names. */
        fun start(program: File, dir: File, voice: File, threads: Int = THREADS): Speaker {
            val pb = ProcessBuilder(program.path, "speak", dir.path, voice.path, threads.toString()).redirectError(File("/dev/null"))
            val environment = pb.environment()
            environment.keys.retainAll(setOf("ANDROID_ROOT", "ANDROID_DATA"))
            val process = pb.start()
            return Speaker(process.inputStream, process.outputStream) { process.destroy() }
        }
    }
}
