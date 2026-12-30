package example.hq.spike.talk

import com.k2fsa.sherpa.onnx.OnlineRecognizer
import example.hq.spike.data.HqClient
import example.hq.spike.voice.Ears
import java.io.DataInputStream
import java.io.File
import java.util.concurrent.LinkedBlockingQueue
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test

/**
 * The phone's real models on recorded speech, on a computer. A diagnostic, not a gate: it runs only when HQ_TALK_MODELS names a
 * folder with the unpacked Kroko folder as `stt`, the files of [TalkParts.voice] as `voice` and `silero_vad.onnx`; HQ_TALK_SPEAK an
 * `hq` built with the `speak` feature, or the example `speak` of `crates/hq-phonon`; HQ_TALK_CLIPS a folder of 16 kHz mono WAV files;
 * and HQ_TALK_LIB the folder of the same release's desktop libraries (`sherpa-onnx-v2.0.1-linux-x64-jni`).
 *
 *     HQ_TALK_MODELS=... HQ_TALK_CLIPS=... HQ_TALK_LIB=... ./gradlew :app:testDebugUnitTest --tests '*TalkLiveTest' --rerun -i
 *
 * With HQ_TALK_HQ (such as http://127.0.0.1:5678), HQ_TALK_HQ_TOKEN and HQ_TALK_SAY (the clips to say, `hi,work,bye`) as well, a
 * whole talk runs through that HQ. It needs a computer that lends its model, or a stand-in for one on the bridge's `-talk.sock`.
 */
class TalkLiveTest {
    private val models = System.getenv("HQ_TALK_MODELS")?.let(::File)
    private val clips = System.getenv("HQ_TALK_CLIPS")?.let(::File)

    private fun voice() = File(models, "voice").let { PhononVoice(PhononVoice.start(File(System.getenv("HQ_TALK_SPEAK")!!), it, File(it, TalkSpeaker.Nine.file)), clock = System::currentTimeMillis) }

    private fun wav(f: File): FloatArray = DataInputStream(f.inputStream().buffered()).use { s ->
        val all = s.readBytes()
        val from = String(all, Charsets.ISO_8859_1).indexOf("data") + 8
        FloatArray((all.size - from) / 2) { ((all[from + it * 2 + 1].toInt() shl 8) or (all[from + it * 2].toInt() and 0xff)) / 32_768f }
    }

    @Test fun recordedSpeechIsHeardAndAnswered() {
        assumeTrue(models != null && clips != null)
        val recognizer = OnlineRecognizer(null, Ears.config(File(models!!, "stt")))
        val detector = SileroDetector(File(models, "silero_vad.onnx"))
        val voice = voice()
        println("voice: %.1f times as fast as speech, at ${voice.rate} Hz".format(voice.pace))
        for (text in listOf("The garage closes at six.", "You have three things due this week, and the invoice for the shelves is still open.")) {
            val from = System.currentTimeMillis()
            var first = 0L
            var made = 0
            voice.say(text, { true }) { if (made == 0) first = System.currentTimeMillis() - from; made += it.size; true }
            println("${text.length} letters: ${made * 1000L / voice.rate} ms of speech, begun after $first ms, made in ${System.currentTimeMillis() - from} ms")
            assertTrue(made > voice.rate / 2)
        }
        for (clip in clips!!.listFiles { f -> f.extension == "wav" }!!.sorted()) {
            var now = 0L
            var slowest = 0L
            val ears = KrokoEars(recognizer)
            val turns = TalkTurns(ears, detector)
            detector.fresh()
            val sound = wav(clip) + FloatArray(TalkTiming.RATE * 3)
            val out = sound.toList().chunked(TalkTiming.FRAME).filter { it.size == TalkTiming.FRAME }.flatMap { frame ->
                now += 32
                val from = System.nanoTime()
                turns.frame(frame.toFloatArray(), now).map { now to it }.also { slowest = maxOf(slowest, (System.nanoTime() - from) / 1_000_000) }
            }
            val heard = out.filter { it.second is Turned.Heard }
            println("${clip.name}: " + heard.joinToString { (at, h) -> (h as Turned.Heard).let { "\"${it.text}\" ${at - it.endedMs} ms after the last word" } } + " (slowest frame $slowest ms)" + if (out.any { it.second is Turned.Resumed }) " went on" else "")
            ears.close()
            if (clip.name == "cough.wav") assertEquals(emptyList<Any>(), heard) else assertTrue(clip.name, heard.isNotEmpty())
        }
        voice.close(); detector.close(); recognizer.release()
    }

    /** Everything but the microphone, the speaker and Android itself. Each clip is said once HQ has gone quiet and its work is back or asks something. */
    @Test fun aWholeTalkRunsThroughHq() {
        val hq = System.getenv("HQ_TALK_HQ")
        assumeTrue(models != null && clips != null && hq != null)
        val said = System.getenv("HQ_TALK_SAY").orEmpty().split(',').map { wav(File(clips!!, "$it.wav")) }
        val from = System.currentTimeMillis()
        fun log(what: String) = println("talk: %5.1f %s".format((System.currentTimeMillis() - from) / 1000.0, what))
        val mic = LinkedBlockingQueue<FloatArray>()
        val phone = object : TalkPhone {
            override fun run(on: () -> Boolean, begin: () -> Boolean, engine: (TalkEngine) -> Unit, tell: (TalkEvent) -> Unit) {
                val recognizer = OnlineRecognizer(null, Ears.config(File(models!!, "stt")))
                val voice = voice()
                val talk = TalkEngine(TalkTurns(KrokoEars(recognizer), SileroDetector(File(models, "silero_vad.onnx"))), voice, clock = System::currentTimeMillis) { event ->
                    if (event is TalkEvent.Sounding) log("began to speak, ${event.waits}")
                    tell(event)
                }
                if (!begin()) return
                engine(talk)
                val speaker = Thread { steps(on) { talk.fill(FloatArray(voice.rate / 50), 0) } }.apply { start() }
                tell(TalkEvent.Ready(earbuds = false))
                val saying = ArrayDeque<Float>()
                steps(on) {
                    mic.poll()?.let { saying.addAll(it.asList()) }
                    talk.sound(FloatArray(TalkTiming.RATE / 50) { saying.removeFirstOrNull() ?: 0.0001f })
                }
                talk.close(); speaker.join(); voice.close()
            }

            /** Fifty times a second, by the clock, however long a step takes. */
            private fun steps(on: () -> Boolean, step: () -> Unit) {
                var next = System.currentTimeMillis()
                while (on()) {
                    step()
                    next += 20
                    Thread.sleep(maxOf(0, next - System.currentTimeMillis()))
                }
            }
        }
        val client = HqClient({ System.getenv("HQ_TALK_HQ_TOKEN").orEmpty() }, hq!!)
        val talk = TalkSession(phone, { TalkSocket(client, it) }) { _, _ -> }
        talk.begin()
        var shown = TalkState()
        var quiet = System.currentTimeMillis()
        val left = ArrayDeque(said)
        while (talk.state.value.phase != TalkPhase.Over && System.currentTimeMillis() - from < 420_000) {
            Thread.sleep(20)
            val now = talk.state.value.copy(level = 0, partial = "")
            if (now != shown) {
                now.lines.drop(shown.lines.size).forEach { log((if (it.owner) "owner: " else "hq: ") + it.text) }
                if (now.jobs != shown.jobs) log("jobs: ${now.jobs}")
                if (now.cards != shown.cards) log("waiting: ${now.cards}")
                if (now.cloud != shown.cloud) log("the words go to ${now.cloud}")
                if (now.plan != shown.plan || now.planning != shown.planning) log("plan ${if (now.planning) "on" else "off"}: ${now.plan}")
                if (now.phase != shown.phase || now.slip != shown.slip || now.looking != shown.looking) log("${now.phase} ${now.slip ?: ""} ${now.looking}")
                shown = now
                quiet = maxOf(quiet, System.currentTimeMillis())
            }
            val waits = if (left.size == 1 && now.jobs.isNotEmpty()) 12_000 else 2_000
            if (now.phase == TalkPhase.On && now.mood == TalkMood.Listening && left.isNotEmpty() && System.currentTimeMillis() - quiet > waits && (now.cards.isNotEmpty() || now.jobs.all { it.came != null })) {
                val words = left.removeFirst()
                mic.add(words)
                log("(speaks)")
                quiet = System.currentTimeMillis() + words.size * 1000L / TalkTiming.RATE + 4_000
            }
        }
        val end = talk.state.value
        log("ended: ${end.how} ${end.why ?: ""}")
        assertEquals("saved", end.how)
        assertTrue(end.lines.any { it.owner } && end.lines.any { !it.owner })
    }
}
