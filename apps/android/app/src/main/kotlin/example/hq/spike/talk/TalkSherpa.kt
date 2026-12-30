package example.hq.spike.talk

import com.k2fsa.sherpa.onnx.GenerationConfig
import com.k2fsa.sherpa.onnx.OfflineTts
import com.k2fsa.sherpa.onnx.OfflineTtsConfig
import com.k2fsa.sherpa.onnx.OfflineTtsModelConfig
import com.k2fsa.sherpa.onnx.OfflineTtsSupertonicModelConfig
import com.k2fsa.sherpa.onnx.OnlineRecognizer
import com.k2fsa.sherpa.onnx.SileroVadModelConfig
import com.k2fsa.sherpa.onnx.Vad
import com.k2fsa.sherpa.onnx.VadModelConfig
import example.hq.spike.voice.LastWords
import java.io.File
import kotlin.math.abs

/** The speech model dictation uses, hearing a talk. [close] gives back only its own stream. */
class KrokoEars(private val engine: OnlineRecognizer) : TalkEars {
    private var stream = engine.createStream()

    override fun hear(sound: FloatArray): String {
        stream.acceptWaveform(sound, TalkTiming.RATE)
        while (engine.isReady(stream)) engine.decode(stream)
        return engine.getResult(stream).text
    }

    override fun finish(): String {
        LastWords.letOut(quiet = { stream.acceptWaveform(FloatArray(it), TalkTiming.RATE) }, ready = { engine.isReady(stream) }, decode = { engine.decode(stream) })
        return engine.getResult(stream).text
    }

    override fun fresh() {
        stream.release()
        stream = engine.createStream()
    }

    fun close() = stream.release()
}

/** Silero, which gives a chance for each frame of 32 ms. When speech starts and stops is for [TalkTurns] to say. */
class SileroDetector(model: File) : SpeechDetector {
    private val vad = Vad(null, VadModelConfig(sileroVadModelConfig = SileroVadModelConfig(model = model.path, windowSize = TalkTiming.FRAME), sampleRate = TalkTiming.RATE, numThreads = 1))

    override fun chance(frame: FloatArray): Float = vad.compute(frame)

    override fun fresh() = vad.reset()

    fun close() = vad.release()
}

/**
 * How much care the voice takes over a line. More rounds sound better and take longer; the phone takes as many as it can while
 * still making a line in half the time it takes to say it.
 */
object TalkCare {
    /** What the chosen voices were heard with on the Mac. */
    const val MOST = 8
    const val LEAST = 3
    private const val SHARE = 0.5

    /** [few] and [more] are the milliseconds [LEAST] and 5 rounds took over a line that lasts [lineMs]. */
    fun rounds(few: Long, more: Long, lineMs: Long): Int {
        val each = (more - few).coerceAtLeast(0) / (SECOND - LEAST).toDouble()
        return (MOST downTo LEAST).firstOrNull { few + each * (it - LEAST) <= lineMs * SHARE } ?: LEAST
    }

    const val SECOND = 5
}

/**
 * Asked by the voice's native code as it works: 1 to go on, 0 to stop. That code looks for `Integer invoke(float[])` by name, which a
 * lambda does not have, so this is a class, and `proguard-rules.pro` keeps its method.
 */
internal class GoOn(private val wanted: () -> Boolean) : (FloatArray) -> Int {
    override fun invoke(soFar: FloatArray): Int = if (wanted()) 1 else 0
}

/** Supertonic 3, HQ's voice before [PhononVoice], for a phone that has it and is too slow for the newer one. [rounds] of 0 is measured on this phone first; see [rounds]. */
class SupertonicVoice(dir: File, private val speaker: Int, rounds: Int = 0, threads: Int = THREADS, private val clock: () -> Long) : TalkVoice {
    private val engine = OfflineTts(
        null,
        OfflineTtsConfig(
            model = OfflineTtsModelConfig(
                supertonic = OfflineTtsSupertonicModelConfig(
                    durationPredictor = File(dir, TalkParts.DURATION).path,
                    textEncoder = File(dir, TalkParts.TEXT).path,
                    vectorEstimator = File(dir, TalkParts.VECTOR).path,
                    vocoder = File(dir, TalkParts.VOCODER).path,
                    ttsJson = File(dir, TalkParts.SETTINGS).path,
                    unicodeIndexer = File(dir, TalkParts.INDEXER).path,
                    voiceStyle = File(dir, TalkParts.STYLE).path,
                ),
                numThreads = threads,
            ),
        ),
    )
    override val rate = engine.sampleRate()

    /** The rounds it settled on, to be kept for the next talk. */
    val rounds: Int

    init {
        // The first line is slow whatever is asked, so it is never one somebody waits for.
        make("Ready.", TalkCare.LEAST) { true }
        this.rounds = if (rounds > 0) rounds else {
            val (few, _) = timed(TalkCare.LEAST)
            val (more, lineMs) = timed(TalkCare.SECOND)
            TalkCare.rounds(few, more, lineMs)
        }
    }

    private fun timed(rounds: Int): Pair<Long, Long> {
        val from = clock()
        val sound = make("I looked at your notes from last week.", rounds) { true }
        return clock() - from to sound.size * 1000L / rate
    }

    override fun say(text: String, wanted: () -> Boolean, take: (FloatArray) -> Boolean) {
        take(fromFirstSound(make(text, rounds, wanted), rate))
    }

    private fun make(text: String, rounds: Int, wanted: () -> Boolean): FloatArray {
        val config = GenerationConfig(sid = speaker, speed = SPEED, numSteps = rounds, extra = mapOf("lang" to "en"))
        return engine.generateWithConfigAndCallback(text.replace('\u0000', ' '), config, GoOn(wanted)).samples
    }

    override fun close() = engine.release()

    companion object {
        const val SPEED = 1.05f
        /** The two fast cores of a budget phone; more threads would wait for its slow ones. A guess to check on a phone. */
        const val THREADS = 2
        private const val SILENT = 0.01f

        /** [sound] without the quiet at its front, which the person would wait through. */
        fun fromFirstSound(sound: FloatArray, rate: Int): FloatArray {
            val at = sound.indexOfFirst { abs(it) > SILENT }
            return if (at < 0) FloatArray(0) else sound.copyOfRange(maxOf(0, at - rate / 100), sound.size)
        }
    }
}
