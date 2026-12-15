package example.hq.spike.ui.chat

import android.content.Context
import android.util.Log
import example.hq.spike.R
import example.hq.spike.voice.Dictation
import example.hq.spike.voice.Ears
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

/** Where dictation into the message box stands: not running, waiting for the microphone, or hearing the owner. */
enum class DictationPhase { Off, Starting, Listening }

/**
 * What the composer needs to show dictation. [rev] goes up each time the words in the box are changed by dictation, and [cursor] is
 * where the cursor belongs then: right after the dictated words, which may be in the middle of what was already written.
 */
data class DictationUi(val phase: DictationPhase = DictationPhase.Off, val cursor: Int = 0, val rev: Int = 0) {
    val active: Boolean get() = phase != DictationPhase.Off
}

/** What listens: the phone's own recogniser, a script in tests. Words come back as they are heard and once more, whole, at the end. */
fun interface Hear {
    suspend fun hear(stop: AtomicBoolean, onRecording: () -> Unit, onPartial: (String) -> Unit): String
}

/**
 * Dictation into the message box. The microphone button listens and the words appear in the box as they are said, at the cursor
 * (over a selected stretch), after what is already written; Stop ends it and the owner carries on typing or taps the microphone again
 * to add more where the cursor is. Nothing here sends: the draft, the files and the chips stay as they are, and Send is the owner's.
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
    private val hear: Hear = Hear { stop, rec, part -> VoiceEngines.ears(app).hear(stop, wait = false, patient = true, patience = Patience.Typing, onRecording = rec, onPartial = part) },
    private val onCall: () -> Boolean = { MicAsk.onCall(app.getSystemService(android.media.AudioManager::class.java)?.mode ?: 0) },
) {
    private var job: Job? = null
    private var stopFlag = AtomicBoolean(false)

    val active: Boolean get() = state.value.dictation.active

    /** Starts listening. The words go in at [from], over the stretch up to [to] when something is selected. */
    fun start(from: Int, to: Int) {
        if (job?.isActive == true) return
        if (onCall()) return say(R.string.chat_voice_on_call)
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
        job = scope.launch {
            try {
                val said = hear.hear(
                    flag,
                    onRecording = { recording.set(true); state.update { it.copy(dictation = it.dictation.copy(phase = DictationPhase.Listening)) } },
                    onPartial = onPartial@{ partial ->
                        if (outside()) { flag.set(true); return@onPartial }
                        // Each partial replaces the last one in place, never adds to it; the box is whole at every moment.
                        val live = Dictation.splice(head, a, partial)
                        written = live.text
                        state.update { it.copy(draft = live.text, dictation = DictationUi(if (recording.get()) DictationPhase.Listening else DictationPhase.Starting, live.cursor, it.dictation.rev + 1)) }
                    },
                ).trim()
                if (outside()) return@launch
                if (said.isEmpty()) {
                    // Nothing was heard: the box is exactly as it was. Stop pressed at once says nothing; a request that gave up does.
                    state.update { it.copy(draft = box, dictation = DictationUi(DictationPhase.Off, b, it.dictation.rev + 1)) }
                    if (!flag.get()) say(R.string.chat_voice_nothing)
                    return@launch
                }
                val done = Dictation.splice(head, a, said)
                state.update { it.copy(draft = done.text, dictation = DictationUi(DictationPhase.Off, done.cursor, it.dictation.rev + 1)) }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Ears.Busy) {
                say(R.string.chat_voice_busy)
            } catch (e: Exception) {
                Log.w(TAG, "dictation into the message box failed", e)
                say(R.string.chat_voice_failed)
            } finally {
                // Whatever happened, the box is the owner's again, and what was heard so far stays as the draft.
                state.update { it.copy(dictation = it.dictation.copy(phase = DictationPhase.Off)) }
                if (state.value.threadId == chat && state.value.draft != box) keep(state.value.draft)
            }
        }
    }

    /** Ends listening. The words heard so far stay in the box; the last of them arrive a moment later. */
    fun stop() {
        stopFlag.set(true)
    }

    /** The view model goes: the microphone is only ever open in front of the owner. */
    fun release() {
        stopFlag.set(true)
    }

    private fun say(id: Int) = state.update { it.copy(notice = Notice(app.getString(id))) }

    /** True when the speech model is on the phone, so dictation stays on it. */
    fun available(): Boolean = VoiceModels(app).ready()

    private companion object {
        const val TAG = "ComposerDictation"
    }
}
