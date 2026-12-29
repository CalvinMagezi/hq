package example.hq.spike.voice

import android.annotation.SuppressLint
import android.content.Context
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import android.os.SystemClock
import com.k2fsa.sherpa.onnx.EndpointConfig
import com.k2fsa.sherpa.onnx.EndpointRule
import com.k2fsa.sherpa.onnx.FeatureConfig
import com.k2fsa.sherpa.onnx.OnlineModelConfig
import com.k2fsa.sherpa.onnx.OnlineRecognizer
import com.k2fsa.sherpa.onnx.OnlineRecognizerConfig
import com.k2fsa.sherpa.onnx.OnlineTransducerModelConfig
import java.io.File
import java.io.IOException
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.locks.ReentrantLock
import kotlin.concurrent.withLock
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.isActive
import kotlinx.coroutines.withContext

/**
 * Speech to text on the phone. Audio goes from the microphone into the recogniser in 100 ms pieces and is dropped
 * as soon as it is read: nothing is written to storage and nothing is sent anywhere. The words go back only to the
 * caller: the voice sheet, or an app that asked for dictation through [OnDeviceRecognitionService].
 */
class Ears(app: Context) {
    private val models = VoiceModels(app)
    @Volatile private var recognizer: OnlineRecognizer? = null
    /** Held while the model loads, so it is loaded once and never let go half-way. */
    private val loadLock = ReentrantLock()
    /** Requests listening now, guarded by [use]; the model is not let go under them. */
    private var users = 0
    private val use = Any()
    /** One microphone user at a time: the voice sheet, or another app's dictation. */
    private val micLock = ReentrantLock()

    /** Another listener holds the microphone. */
    class Busy : Exception("the microphone is in use by another request")

    suspend fun prepare() = withContext(Dispatchers.Default) { load() }

    val loaded: Boolean get() = recognizer != null

    /** Loads the model, on the calling thread; takes seconds on a budget phone. */
    fun load() = loadLock.withLock { if (recognizer == null) recognizer = OnlineRecognizer(null, config(models.stt)) }

    /** Runs [block] with the model and the one microphone, on the calling thread: a live talk, which reads the microphone itself. Throws [Busy] when another request listens. */
    fun <T> lent(block: (OnlineRecognizer) -> T): T {
        if (!micLock.tryLock()) throw Busy()
        synchronized(use) { users++ }
        try {
            load()
            return block(recognizer ?: throw IllegalStateException("recogniser did not load"))
        } finally {
            synchronized(use) { users-- }
            micLock.unlock()
        }
    }

    /** Runs [block] with the model but not the microphone, on the calling thread: writing out a recording. Dictation carries on beside it. */
    fun <T> borrow(block: (OnlineRecognizer) -> T): T {
        synchronized(use) { users++ }
        try {
            load()
            return block(recognizer ?: throw IllegalStateException("recogniser did not load"))
        } finally {
            synchronized(use) { users-- }
        }
    }

    /** Gives the model's memory back. False, and nothing changes, while someone listens or it is loading. */
    fun unload(): Boolean = synchronized(use) {
        if (users > 0 || !loadLock.tryLock()) return false
        try {
            recognizer?.release()
            recognizer = null
            true
        } finally {
            loadLock.unlock()
        }
    }

    /**
     * Listens until a pause ends the request, [stop] is set, or the time limit; returns what was said. Each caller
     * owns its [stop] flag, so ending one request never ends another. With [wait] false a busy microphone throws
     * [Busy] at once instead of queueing. With [patient] true a short pause does not end the request: it ends after
     * [Patience.pauseMs] with no new words, or when [stop] is set, so a person who stops to think is not cut off.
     */
    // Every caller holds the microphone permission: the voice screen asks for it, and Android checks dictation callers.
    @SuppressLint("MissingPermission")
    suspend fun hear(stop: AtomicBoolean, wait: Boolean = true, patient: Boolean = false, patience: Patience = Patience.Default, onRecording: () -> Unit, onPartial: (String) -> Unit, onLoad: (Load) -> Unit = {}): String =
        withContext(Dispatchers.IO) {
            if (wait) micLock.lock() else if (!micLock.tryLock()) throw Busy()
            synchronized(use) { users++ }
            try {
                hearLocked(stop, patient, patience, onRecording, onPartial, onLoad) { isActive }
            } finally {
                synchronized(use) { users-- }
                micLock.unlock()
            }
        }

    /** The microphone records before the recogniser is loaded: what was said meanwhile waits in an [AudioBacklog]. */
    enum class Load { Waiting, Slow, Ready }

    /** [onRecording] fires once the microphone really records; opening it takes up to a second on a budget phone. */
    private fun hearLocked(stop: AtomicBoolean, patient: Boolean, patience: Patience, onRecording: () -> Unit, onPartial: (String) -> Unit, onLoad: (Load) -> Unit, active: () -> Boolean): String {
        var loader: Thread? = null
        val minBuffer = AudioRecord.getMinBufferSize(RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT)
        val mic = AudioRecord(MediaRecorder.AudioSource.VOICE_RECOGNITION, RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT, maxOf(minBuffer, BUFFER_BYTES))
        var stream: com.k2fsa.sherpa.onnx.OnlineStream? = null
        val chunk = ShortArray(CHUNK)
        return try {
            if (mic.state != AudioRecord.STATE_INITIALIZED) throw IOException("microphone did not open")
            mic.startRecording()
            // Another app (a call, a recorder) holds the microphone: Android starts the stream but never records.
            if (MicAsk.blocked(mic.recordingState == AudioRecord.RECORDSTATE_RECORDING, android.os.Build.VERSION.SDK_INT, silenced(mic))) throw Busy()
            var n = mic.read(chunk, 0, chunk.size)
            if (n < 0) throw IOException("microphone did not start")
            onRecording()
            // The microphone is open before the model starts loading, so the load never delays the first words.
            if (recognizer == null) {
                onLoad(Load.Waiting)
                loader = Thread({ runCatching { load() } }, "ears-load").also { it.start() }
            } else onLoad(Load.Ready)
            val started = SystemClock.elapsedRealtime()
            val backlog = AudioBacklog(BACKLOG_CHUNKS)
            var slow = false
            // True while the last piece read has been neither decoded nor kept.
            var unfed = true
            // True when the engine's own pause rule ended it: the words are out already, so nothing more is waited for.
            var settled = false
            var shown = ""
            var streamAt = 0L
            var changedAt = 0L
            val longest = if (patient) patience.longestMs else LONGEST_REQUEST_MS
            while (active() && !stop.get() && SystemClock.elapsedRealtime() - started < longest) {
                val engine = recognizer
                if (engine == null) {
                    if (loader?.isAlive == false && recognizer == null) throw IllegalStateException("recogniser did not load")
                    backlog.add(chunk, n)
                    unfed = false
                    if (!slow && SystemClock.elapsedRealtime() - started > SLOW_LOAD_MS) { slow = true; onLoad(Load.Slow) }
                } else {
                    val st = stream ?: engine.createStream().also { s ->
                        stream = s
                        streamAt = SystemClock.elapsedRealtime()
                        changedAt = streamAt
                        backlog.drain().forEach { piece -> feed(s, piece, piece.size) }
                        if (loader != null) onLoad(Load.Ready)
                    }
                    feed(st, chunk, n)
                    unfed = false
                    while (engine.isReady(st)) engine.decode(st)
                    val text = engine.getResult(st).text
                    if (text != shown) {
                        shown = text
                        changedAt = SystemClock.elapsedRealtime()
                        onPartial(readable(text, !patient))
                    }
                    if (patient) {
                        // Our own pause rule instead of the engine's: nothing said for a while ends it, a pause after words waits longer.
                        val quiet = SystemClock.elapsedRealtime() - changedAt
                        if (text.isBlank() && SystemClock.elapsedRealtime() - streamAt > patience.nothingMs) break
                        if (text.isNotBlank() && quiet > patience.pauseMs) break
                    } else if (engine.isEndpoint(st)) {
                        settled = SystemClock.elapsedRealtime() - started < longest
                        break
                    }
                }
                n = mic.read(chunk, 0, chunk.size)
                if (n < 0) throw IOException("microphone read failed ($n)")
                unfed = true
            }
            // What was said before Stop and not read yet: decoding on a slow phone lets it pile up in the microphone's buffer.
            val late = buildList {
                if (unfed && n > 0) add(chunk.copyOf(n))
                if (!settled && active()) addAll(unread(mic))
            }
            mic.stop()
            // Stopped before the model was ready: what was said is waiting, so wait for the model instead of dropping it.
            if (recognizer == null && active()) {
                loader?.join(LOAD_WAIT_MS)
                if (recognizer == null) throw IllegalStateException("recogniser did not load")
                onLoad(Load.Ready)
            }
            val engine = recognizer
            val st = stream ?: engine?.takeIf { active() }?.createStream()?.also { s ->
                stream = s
                backlog.drain().forEach { piece -> feed(s, piece, piece.size) }
            }
            if (engine == null || st == null) "" else {
                late.forEach { piece -> feed(st, piece, piece.size) }
                if (!settled) LastWords.letOut(quiet = { st.acceptWaveform(FloatArray(it), RATE) }, ready = { engine.isReady(st) }, decode = { engine.decode(st) })
                st.inputFinished()
                while (engine.isReady(st)) engine.decode(st)
                readable(engine.getResult(st).text, !patient)
            }
        } finally {
            chunk.fill(0)
            runCatching { mic.stop() }
            mic.release()
            stream?.release()
        }
    }

    /** What the microphone recorded and nobody has read yet, without waiting for more. */
    private fun unread(mic: AudioRecord): List<ShortArray> = buildList {
        val piece = ShortArray(CHUNK)
        while (size < BUFFER_CHUNKS) {
            val n = mic.read(piece, 0, piece.size, AudioRecord.READ_NON_BLOCKING)
            if (n <= 0) break
            add(piece.copyOf(n))
        }
        piece.fill(0)
    }

    private fun feed(stream: com.k2fsa.sherpa.onnx.OnlineStream, samples: ShortArray, n: Int) =
        stream.acceptWaveform(FloatArray(n) { samples[it] / PCM_SCALE }, RATE)

    /** From Android 10 the system can silence a client that is recording while another app has priority. */
    private fun silenced(mic: AudioRecord): Boolean {
        if (android.os.Build.VERSION.SDK_INT < 29) return false
        return mic.activeRecordingConfiguration?.isClientSilenced == true
    }

    internal companion object {
        private const val RATE = 16_000
        const val CHUNK = RATE / 10
        const val PCM_SCALE = 32_768f
        /** Ten seconds of 16-bit audio, so decoding what waited for the model never makes Android drop what is said meanwhile. */
        const val BUFFER_BYTES = RATE * 2 * 10
        const val BUFFER_CHUNKS = BUFFER_BYTES / 2 / CHUNK
        const val LONGEST_REQUEST_MS = 30_000L
        /** Past this the voice sheet's label falls back to Getting ready. */
        const val SLOW_LOAD_MS = 2_500L
        /** Fifteen seconds in 100 ms pieces; past that the oldest audio is dropped. */
        const val BACKLOG_CHUNKS = 150
        /** How long a stopped request waits for a model that is still loading. */
        const val LOAD_WAIT_MS = 30_000L
        const val FEATURE_DIM = 80
        const val THREADS = 2
        /** Silence that ends a request once something was said; short enough to feel like a conversation. */
        const val END_PAUSE_S = 1.0f
        /** Silence that gives up when nothing was said at all. */
        const val NOTHING_SAID_S = 4.0f
        const val LONGEST_UTTERANCE_S = 30f

        fun config(dir: File) = OnlineRecognizerConfig(
            featConfig = FeatureConfig(sampleRate = RATE, featureDim = FEATURE_DIM),
            modelConfig = OnlineModelConfig(
                transducer = OnlineTransducerModelConfig(
                    encoder = File(dir, VoiceModels.STT_ENCODER).path,
                    decoder = File(dir, VoiceModels.STT_DECODER).path,
                    joiner = File(dir, VoiceModels.STT_JOINER).path,
                ),
                tokens = File(dir, VoiceModels.STT_TOKENS).path,
                numThreads = THREADS,
                modelType = "zipformer2",
            ),
            endpointConfig = EndpointConfig(
                rule1 = EndpointRule(false, NOTHING_SAID_S, 0f),
                rule2 = EndpointRule(true, END_PAUSE_S, 0f),
                rule3 = EndpointRule(false, 0f, LONGEST_UTTERANCE_S),
            ),
            enableEndpoint = true,
            decodingMethod = "greedy_search",
        )

        /**
         * Text from a model that writes all capitals is lowered; a model that writes proper case keeps its names. The first letter
         * is made a capital unless [capital] is false: the voice sheet splices words into what is already written and decides that itself.
         */
        fun readable(text: String, capital: Boolean = true): String {
            val trimmed = text.trim()
            val cased = if (trimmed.any { it.isLowerCase() }) trimmed else trimmed.lowercase()
            return if (capital) cased.replaceFirstChar { it.titlecase() } else cased
        }
    }
}

/**
 * How long a patient request waits: [pauseMs] after the last words, [nothingMs] when nothing was said at all, [longestMs] in total.
 * The engine's own rule is a one-second pause. The voice sheet checks the words before they go, so it ends on a short pause; the
 * message box has a Stop button, so it keeps listening through long pauses and only gives up when it has been forgotten.
 */
class Patience(val pauseMs: Long, val nothingMs: Long, val longestMs: Long) {
    companion object {
        /** A person who is composing a message talks for longer, with pauses; a minute per tap, then one tap carries on. */
        val Default = Patience(pauseMs = 2_000L, nothingMs = 5_000L, longestMs = 60_000L)

        /** Dictating into the message box: ended by Stop, or by a quiet stretch (20 s) once words were said, 10 s when none were, or three minutes. */
        val Typing = Patience(pauseMs = 20_000L, nothingMs = 10_000L, longestMs = 180_000L)
    }
}

/** The last few seconds of audio heard before the recogniser was ready: the oldest pieces go first once it is full. */
class AudioBacklog(private val maxChunks: Int) {
    private val pieces = ArrayDeque<ShortArray>()

    fun add(chunk: ShortArray, n: Int) {
        pieces.addLast(chunk.copyOf(n))
        while (pieces.size > maxChunks) pieces.removeFirst()
    }

    /** Everything kept, oldest first, and empties the backlog. */
    fun drain(): List<ShortArray> = pieces.toList().also { pieces.clear() }
}
