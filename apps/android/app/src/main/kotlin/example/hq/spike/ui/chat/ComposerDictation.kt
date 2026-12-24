package example.hq.spike.ui.chat

import android.content.Context
import android.os.SystemClock
import android.util.Log
import example.hq.spike.R
import example.hq.spike.measure.Counter
import example.hq.spike.measure.Counters
import example.hq.spike.voice.Dictation
import example.hq.spike.voice.Ears
import example.hq.spike.voice.MediaPause
import example.hq.spike.voice.MicAsk
import example.hq.spike.voice.Patience
import example.hq.spike.voice.VoiceEngines
import example.hq.spike.voice.VoiceModels
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/**
 * Where dictation into the message box stands: not running, waiting for the microphone to open, hearing the owner, or stopped and
 * waiting for the speech model to finish the words. The owner is told to talk only in [Listening].
 */
enum class DictationPhase { Off, Starting, Listening, Finishing }

/**
 * What the composer needs to show dictation. [rev] goes up each time the words in the box are changed by dictation, and [cursor] is
 * where the cursor belongs then: right after the dictated words, which may be in the middle of what was already written. [cold] is
 * true while the speech model is still loading: what is said is kept and the words show in a moment.
 */
data class DictationUi(val phase: DictationPhase = DictationPhase.Off, val cursor: Int = 0, val rev: Int = 0, val cold: Boolean = false) {
    val active: Boolean get() = phase != DictationPhase.Off
}

/** What listens: the phone's own recogniser, a script in tests. Words come back as they are heard and once more, whole, at the end. */
fun interface Hear {
    suspend fun hear(stop: AtomicBoolean, onRecording: () -> Unit, onPartial: (String) -> Unit, onLoad: (Ears.Load) -> Unit): String
}

/**
 * Dictation into the message box. The microphone button listens and the words appear in the box as they are said, at the cursor
 * (over a selected stretch), after what is already written; Stop ends it and the owner carries on typing or taps the microphone again
 * to add more where the cursor is. Nothing here sends by itself: the draft, the files and the chips stay as they are, and Send is the
 * owner's. Send pressed while it listens stops it first and sends once the last words are in ([finish]).
 *
 * Attaching a photo or a file opens one of the system's own screens. If that takes HQ off the screen the microphone closes, as it
 * must, and opens again when the owner comes back ([expectAway], [left], [returned]).
 *
 * It is the same recogniser as the voice sheet: on this phone, no network, no audio kept. If the speech model is not on the phone the
 * shell sends the owner to where it is fetched, so audio can never go to a cloud recogniser from here.
 */
class ComposerDictation(
    private val app: Context,
    private val state: MutableStateFlow<ChatUiState>,
    private val scope: CoroutineScope,
    /** Keeps the finished words as the draft (and tells the draft keeper). */
    private val keep: (String) -> Unit,
    private val hear: Hear = Hear { stop, rec, part, load -> VoiceEngines.ears(app).hear(stop, wait = false, patient = true, patience = Patience.Typing, onRecording = rec, onPartial = part, onLoad = load) },
    private val onCall: () -> Boolean = { MicAsk.onCall(app.getSystemService(android.media.AudioManager::class.java)?.mode ?: 0) },
    /** Pauses a video or music while the microphone listens, so it hears the owner and not them. */
    private val pause: MediaPause = MediaPause(app.getSystemService(android.media.AudioManager::class.java)),
    private val now: () -> Long = SystemClock::elapsedRealtime,
    private val count: (Counter, Int) -> Unit = { counter, slot -> Counters.get(app).bump(counter, slot) },
    /** Words landed in the box between `from` and `to`, to be looked over. Not called when they are sent at once. */
    private val heard: (text: String, from: Int, to: Int) -> Unit = { _, _, _ -> },
) {
    private var job: Job? = null
    private var stopFlag = AtomicBoolean(false)
    /** What to do once the words are all in: send them. */
    private var then: (() -> Unit)? = null
    private var awayAskedAt: Long? = null
    private var resumeFrom: Pair<Long, String?>? = null

    val active: Boolean get() = state.value.dictation.active

    /** Starts listening. The words go in at [from], over the stretch up to [to] when something is selected. */
    fun start(from: Int, to: Int) {
        if (job?.isActive == true) return
        if (onCall()) return say(R.string.chat_voice_on_call)
        val tapped = now()
        then = null
        resumeFrom = null
        awayAskedAt = null
        val begin = state.value
        val box = begin.draft
        val a = from.coerceIn(0, box.length)
        val b = to.coerceIn(a, box.length)
        // What stays when the selection goes: new words are fitted into this at [a], and the owner's own words are never touched otherwise.
        val head = box.removeRange(a, b)
        val flag = AtomicBoolean(false).also { stopFlag = it }
        val chat = begin.threadId
        val recording = AtomicBoolean(false)
        var written = box
        // Typing, a thread change or a send under dictation would make the live words land on the wrong text: dictation lets go instead.
        fun outside(): Boolean = state.value.draft != written || state.value.threadId != chat
        state.update { it.copy(dictation = DictationUi(DictationPhase.Starting, a, it.dictation.rev + 1)) }
        pause.hold()
        job = scope.launch {
            var whole = false
            val ready = AtomicBoolean(false)
            val first = AtomicBoolean(true)
            fun took(counter: Counter) = count(counter, slotFor(now() - tapped))
            try {
                val said = hear.hear(
                    flag,
                    onRecording = {
                        recording.set(true)
                        took(Counter.MicTapToOpen)
                        // Stopped before it opened: it never says it is listening, so there is no tick for words it will not take.
                        if (!flag.get()) state.update { it.copy(dictation = it.dictation.copy(phase = DictationPhase.Listening)) }
                    },
                    onLoad = { load ->
                        // The first word from the recogniser says whether it was already in memory when the microphone opened.
                        if (first.getAndSet(false)) {
                            if (load == Ears.Load.Ready) count(Counter.SpeechReadyOnTap, 0)
                            count(Counter.SpeechReadyOnTap, 1)
                        }
                        if (load == Ears.Load.Ready && ready.compareAndSet(false, true)) took(Counter.MicTapToReady)
                        state.update { it.copy(dictation = it.dictation.copy(cold = load != Ears.Load.Ready)) }
                    },
                    onPartial = onPartial@{ partial ->
                        if (outside()) { flag.set(true); return@onPartial }
                        // Each partial replaces the last one in place, never adds to it; the box is whole at every moment.
                        val live = Dictation.splice(head, a, partial)
                        written = live.text
                        state.update {
                            val phase = when { it.dictation.phase == DictationPhase.Finishing -> DictationPhase.Finishing; recording.get() -> DictationPhase.Listening; else -> DictationPhase.Starting }
                            it.copy(draft = live.text, dictation = DictationUi(phase, live.cursor, it.dictation.rev + 1))
                        }
                    },
                ).trim()
                if (outside()) return@launch
                if (said.isEmpty()) {
                    // Nothing was heard: the box is exactly as it was. Stop pressed at once says nothing; a request that gave up does.
                    state.update { it.copy(draft = box, dictation = DictationUi(DictationPhase.Off, b, it.dictation.rev + 1)) }
                    // Send with nothing to send must not look like it did nothing at all.
                    if (!flag.get() || (then != null && !state.value.canSend)) say(R.string.chat_voice_nothing)
                    whole = true
                    return@launch
                }
                val done = Dictation.splice(head, a, said)
                state.update { it.copy(draft = done.text, dictation = DictationUi(DictationPhase.Off, done.cursor, it.dictation.rev + 1)) }
                whole = true
                if (then == null) heard(done.text, a, done.cursor)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Ears.Busy) {
                say(R.string.chat_voice_busy)
            } catch (e: Exception) {
                Log.w(TAG, "dictation into the message box failed", e)
                say(R.string.chat_voice_failed)
            } finally {
                // Whatever happened, the box is the owner's again, and what was heard so far stays as the draft.
                state.update { it.copy(dictation = it.dictation.copy(phase = DictationPhase.Off, cold = false)) }
                pause.release()
                if (state.value.threadId == chat && state.value.draft != box) keep(state.value.draft)
                val after = then
                then = null
                // Never after a failure or in another chat: the owner looks at the words first.
                if (whole && state.value.threadId == chat) after?.invoke()
            }
        }
    }

    /** Ends listening. The words heard so far stay in the box; the last of them arrive a moment later. */
    fun stop() {
        stopFlag.set(true)
        // The last words are a moment away (longer with the model still loading): say so at once instead of going on looking like it listens.
        state.update { if (it.dictation.phase == DictationPhase.Listening || it.dictation.active && it.dictation.cold) it.copy(dictation = it.dictation.copy(phase = DictationPhase.Finishing)) else it }
    }

    /** Ends listening, then runs [after] once the last words are in the box. With nothing listening it runs at once. */
    fun finish(after: () -> Unit) {
        if (job?.isActive != true) return after()
        then = after
        stop()
    }

    /** One of the system's screens is about to open from the composer (a photo, a file, the camera). */
    fun expectAway() {
        if (active && !stopFlag.get()) awayAskedAt = now()
    }

    /** HQ left the screen: the microphone closes. It is to open again only if the screen that covers HQ was asked for just now. */
    fun left() {
        val asked = awayAskedAt
        awayAskedAt = null
        if (asked != null && now() - asked < AWAY_STARTS_MS && active && !stopFlag.get()) resumeFrom = now() to state.value.threadId
        stop()
    }

    /** HQ is in front again. Listening carries on where the cursor is, unless the app is [locked] or the owner was long away. */
    fun returned(locked: Boolean) {
        val (at, chat) = resumeFrom ?: return
        resumeFrom = null
        if (locked || now() - at > RESUME_WITHIN_MS) return
        val before = job
        scope.launch {
            before?.join()
            if (state.value.threadId != chat) return@launch
            val cursor = state.value.dictation.cursor.coerceIn(0, state.value.draft.length)
            start(cursor, cursor)
        }
    }

    /** The view model goes: the microphone is only ever open in front of the owner. */
    fun release() {
        then = null
        resumeFrom = null
        stopFlag.set(true)
        pause.release()
    }

    private fun say(id: Int) = state.update { it.copy(notice = Notice(app.getString(id))) }

    /** True when the speech model is on the phone, so dictation stays on it. */
    fun available(): Boolean = VoiceModels(app).ready()

    companion object {
        private const val TAG = "ComposerDictation"
        /** A picker the composer asked for covers HQ within this long; leaving later is the owner's own doing. */
        const val AWAY_STARTS_MS = 5_000L
        /** Longer than this in a picker and the microphone stays closed. */
        const val RESUME_WITHIN_MS = 3 * 60_000L

        /** The counter's slot for a wait after the tap: under 0.3 s, under 1 s, under 3 s, longer. */
        fun slotFor(ms: Long): Int = when { ms < 300 -> 0; ms < 1_000 -> 1; ms < 3_000 -> 2; else -> 3 }
    }
}
