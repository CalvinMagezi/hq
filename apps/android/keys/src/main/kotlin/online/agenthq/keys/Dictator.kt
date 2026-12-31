package online.agenthq.keys

import android.Manifest
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.speech.RecognitionListener
import android.speech.RecognitionService
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import android.view.inputmethod.InputConnection

/**
 * What the mic is doing. [Problem.message] is a string resource that says what to do about it; with [Problem.setup] a tap on the
 * line opens HQ's screen that does it.
 */
internal sealed interface VoiceState {
    data object Off : VoiceState
    data object Starting : VoiceState
    data object Listening : VoiceState
    data class Problem(val message: Int, val setup: Boolean = false) : VoiceState
}

/** The HQ app, whose speech model does the listening. */
private const val HQ_PACKAGE = "online.agenthq.app"
/** HQ's screen that fetches the speech model and asks for the mic (`VoiceSetupActivity`). */
private const val ACTION_VOICE_SETUP = "online.agenthq.action.VOICE_SETUP"
/** Tells HQ this is someone dictating: it waits through pauses and ends on stop. */
private const val EXTRA_DICTATE = "online.agenthq.extra.DICTATE"
/** How long a key waits for the last words before it goes in anyway: long enough for a model that is still loading. */
internal const val LAST_WORDS_WAIT_MS = 5_000L

/**
 * Speech to text by way of the HQ app's own on-device recogniser, so the keyboard carries no model and still
 * has no network permission. Only HQ is ever asked: never the phone's default recogniser, and only an HQ app
 * signed with the same key as this keyboard. Words show in the text box as they are heard.
 */
internal class Dictator(
    private val context: Context,
    private val connection: () -> InputConnection?,
    private val onState: (VoiceState) -> Unit,
    private val find: (Context) -> ComponentName? = ::hqRecognizer,
) {
    private var recognizer: SpeechRecognizer? = null
    private var before = ""
    private var heard = false
    private var listening = false
    /** Told to stop, and the last words are not back yet. */
    private var finishing = false
    /** Keys pressed meanwhile, to go in after those words. */
    private val waiting = mutableListOf<() -> Unit>()
    private val handler = Handler(Looper.getMainLooper())
    private val giveUp = Runnable { cancel() }

    val active: Boolean get() = recognizer != null

    fun allowed(): Boolean = context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED

    fun start() {
        if (active) return
        // Before Android 12 the system did not check who may use another app's recogniser, so HQ keeps it off.
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) return onState(VoiceState.Problem(R.string.voice_needs_android_12))
        val hq = find(context) ?: return onState(VoiceState.Problem(R.string.voice_needs_hq))
        before = connection()?.getTextBeforeCursor(LOOKBACK, 0)?.toString().orEmpty()
        heard = false
        listening = false
        val made = SpeechRecognizer.createSpeechRecognizer(context, hq)
        recognizer = made
        made.setRecognitionListener(Listener(made))
        onState(VoiceState.Starting)
        made.startListening(
            Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
                .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
                .putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true)
                .putExtra(EXTRA_DICTATE, true),
        )
    }

    /**
     * The mic was tapped again: hear no more, and put in what was said. When it has not begun to listen, or was
     * already told to stop and HQ does not answer, it ends here instead of waiting.
     */
    fun stop() {
        if (!listening) return cancel()
        listening = false
        finishing = true
        recognizer?.stopListening()
    }

    /**
     * A key was pressed while the mic was on. Words come back a second or so after they are said, so ending at once
     * would lose the last of them: the mic stops, and [key] runs once they are in. False when there is nothing to
     * wait for (the mic is off, or was not listening yet), and the caller types the key itself.
     */
    fun finishThen(key: () -> Unit): Boolean {
        if (listening) stop()
        if (!finishing) {
            cancel()
            return false
        }
        if (waiting.isEmpty()) handler.postDelayed(giveUp, LAST_WORDS_WAIT_MS)
        waiting.add(key)
        return true
    }

    /** The text box is going away: ends, and keys still waiting go nowhere. */
    fun drop() {
        waiting.clear()
        cancel()
    }

    /** Ends at once, keeping the words already in the box; keys that were waiting go in after them. */
    fun cancel() {
        if (!active) return
        connection()?.finishComposingText()
        recognizer?.cancel()
        done(VoiceState.Off)
    }

    private fun done(state: VoiceState) {
        handler.removeCallbacks(giveUp)
        recognizer?.destroy()
        recognizer = null
        listening = false
        finishing = false
        val keys = waiting.toList()
        waiting.clear()
        // Someone already typing does not need to be told that nothing was heard.
        onState(if (keys.isEmpty()) state else VoiceState.Off)
        keys.forEach { it() }
    }

    private inner class Listener(private val mine: SpeechRecognizer) : RecognitionListener {
        // A recogniser that was cancelled can still report; only the current one is listened to.
        private val current get() = recognizer === mine

        override fun onReadyForSpeech(params: Bundle?) {
            if (!current) return
            listening = true
            onState(VoiceState.Listening)
        }

        override fun onPartialResults(partialResults: Bundle?) {
            if (!current) return
            val words = spoken(partialResults) ?: return
            heard = true
            connection()?.setComposingText(joinSpoken(before, words), 1)
        }

        override fun onResults(results: Bundle?) {
            if (!current) return
            val words = spoken(results)
            if (words != null) connection()?.commitText(joinSpoken(before, words), 1) else connection()?.finishComposingText()
            done(VoiceState.Off)
        }

        override fun onError(error: Int) {
            if (!current) return
            connection()?.finishComposingText()
            done(
                when (error) {
                    SpeechRecognizer.ERROR_NO_MATCH, SpeechRecognizer.ERROR_SPEECH_TIMEOUT ->
                        if (heard) VoiceState.Off else VoiceState.Problem(R.string.voice_nothing)
                    SpeechRecognizer.ERROR_LANGUAGE_UNAVAILABLE -> VoiceState.Problem(R.string.voice_no_model, setup = true)
                    SpeechRecognizer.ERROR_RECOGNIZER_BUSY -> VoiceState.Problem(R.string.voice_busy)
                    SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS -> VoiceState.Problem(R.string.voice_no_permission, setup = true)
                    else -> VoiceState.Problem(R.string.voice_failed)
                },
            )
        }

        override fun onBeginningOfSpeech() = Unit
        override fun onRmsChanged(rmsdB: Float) = Unit
        override fun onBufferReceived(buffer: ByteArray?) = Unit
        override fun onEndOfSpeech() = Unit
        override fun onEvent(eventType: Int, params: Bundle?) = Unit

        private fun spoken(results: Bundle?): String? =
            results?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)?.firstOrNull()?.takeIf { it.isNotBlank() }
    }
}

/** Opens HQ's voice setup, from the keyboard. */
internal fun voiceSetupIntent(): Intent = Intent(ACTION_VOICE_SETUP).setPackage(HQ_PACKAGE).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)

/** HQ's recogniser, and only from an HQ app signed with the same key as this keyboard. */
private fun hqRecognizer(context: Context): ComponentName? {
    val packages = context.packageManager
    if (packages.checkSignatures(context.packageName, HQ_PACKAGE) != PackageManager.SIGNATURE_MATCH) return null
    val info = packages.queryIntentServices(Intent(RecognitionService.SERVICE_INTERFACE).setPackage(HQ_PACKAGE), 0)
        .firstOrNull()?.serviceInfo ?: return null
    return ComponentName(info.packageName, info.name)
}

/** Dictated words joined to the text [before] the cursor: a space where one is missing, a capital to open a sentence. */
internal fun joinSpoken(before: String, spoken: String): String {
    var words = spoken.trim().replace(LONE_I, "I")
    val tail = before.trimEnd(' ', '\t')
    if (tail.isEmpty() || tail.last() in ".?!\n") words = words.replaceFirstChar { it.titlecase() }
    val space = if (before.isEmpty() || before.last().isWhitespace() || before.last() in "([{\"“‘") "" else " "
    return space + words
}

private val LONE_I = Regex("""\bi\b""")
