package example.hq.spike.voice

import android.app.KeyguardManager
import android.content.Context
import android.app.assist.AssistContent
import android.app.assist.AssistStructure
import android.content.Intent
import android.graphics.Bitmap
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.RemoteException
import android.service.voice.VoiceInteractionService
import android.service.voice.VoiceInteractionSession
import android.service.voice.VoiceInteractionSessionService
import android.speech.RecognitionService
import android.speech.SpeechRecognizer
import android.util.Log
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch

/**
 * The service Android binds once the owner picks AgentHQ under Settings, Apps, Default apps, Digital assistant
 * app, and again after every boot once the phone is unlocked. Holding Home (or the assist gesture) opens a session.
 */
class AssistantService : VoiceInteractionService() {
    override fun onReady() {
        super.onReady()
        // Everything Android can offer stays on: the app's own description of the page (its web address), the words drawn on screen
        // (read into memory, sent only on the owner's tap) and a picture of the screen (sent with the question, unless the owner takes
        // it off the sheet; never taken for a bank, money, password or lock-screen app, see ScreenPictureRules).
        setDisabledShowContext(0)
        example.hq.spike.measure.Counters.get(this).set(example.hq.spike.measure.Counter.AssistantChosen, 1)
        Log.i(TAG, "assistant ready")
    }

    override fun onShutdown() {
        super.onShutdown()
        example.hq.spike.measure.Counters.get(this).set(example.hq.spike.measure.Counter.AssistantChosen, 0)
    }
}

class AssistantSessionService : VoiceInteractionSessionService() {
    override fun onNewSession(args: Bundle?): VoiceInteractionSession = AssistantSession(this)
}

/**
 * Draws nothing itself: it opens the voice screen, which asks for the unlock first, and steps aside. When Android offers the
 * screen it waits a moment for the app's description of it (the web address of a page or video) and for a picture of it before
 * opening, so the question can say, and show, what the owner was looking at.
 *
 * Android may put the session away during that moment, and refuses, by throwing, to open anything from one it has put away. The
 * owner held Home, so the session then asks once to be shown again and opens at once; a press never ends the app.
 */
class AssistantSession(context: Context) : VoiceInteractionSession(context) {
    private enum class Press { Waiting, Opened, Over }

    private val handler = Handler(Looper.getMainLooper())
    private var press = Press.Over
    private val openAfterWait = Runnable { open() }
    /** This press has been shown a second time already; there is no third. */
    private var again = false
    /** Which pieces Android promised this press, and which have come; the sheet opens when all that were promised are in, or after a short wait. */
    private var wantAssist = false
    private var wantShot = false
    private var gotAssist = false
    private var gotShot = false
    private var app: String? = null
    private var appLabel = ""
    private var shot: Bitmap? = null

    override fun onShow(args: Bundle?, showFlags: Int) {
        super.onShow(args, showFlags)
        handler.removeCallbacks(openAfterWait)
        // Locked: nothing opens and the microphone stays off. The owner unlocks and asks again.
        if (context.getSystemService(KeyguardManager::class.java).isKeyguardLocked) {
            press = Press.Over
            return hide()
        }
        press = Press.Waiting
        // The same press once more: what it has read of the screen stays.
        if (args?.getBoolean(AGAIN) == true) return open()
        again = false
        wantAssist = showFlags and SHOW_WITH_ASSIST != 0
        wantShot = showFlags and SHOW_WITH_SCREENSHOT != 0
        gotAssist = false
        gotShot = false
        app = null
        appLabel = ""
        shot = null
        ScreenContexts.begin(off = !wantAssist)
        if (!wantAssist && !wantShot) return open()
        handler.postDelayed(openAfterWait, CONTEXT_WAIT_MS)
    }

    /** The app under the sheet describing what it shows. Its address and title are read for the question; its text is read too but stays in memory until the owner taps Share. */
    @Suppress("DEPRECATION", "OVERRIDE_DEPRECATION")
    override fun onHandleAssist(data: Bundle?, structure: AssistStructure?, content: AssistContent?) {
        super.onHandleAssist(data, structure, content)
        if (press == Press.Over) return
        ScreenContexts.set(ScreenContexts.read(context, structure?.activityComponent, content?.webUri, content?.structuredData))
        // The words on screen are read into memory only; they leave the phone only if the owner taps Share on the sheet.
        ScreenContexts.setText(structure?.let { readText(it) })
        app = structure?.activityComponent?.packageName
        appLabel = AssistNode.label(context, structure?.activityComponent).orEmpty()
        gotAssist = true
        openWhenComplete()
    }

    /** The picture of the screen. It is kept only when the app is known and allowed, which may be known before or after this arrives. */
    override fun onHandleScreenshot(screenshot: Bitmap?) {
        super.onHandleScreenshot(screenshot)
        if (press == Press.Over) return
        shot = screenshot
        gotShot = true
        // Late: the sheet is already up, and the next question still carries the picture.
        if (press == Press.Opened) keepPicture() else openWhenComplete()
    }

    private fun openWhenComplete() {
        if ((!wantAssist || gotAssist) && (!wantShot || gotShot)) open()
    }

    /** Shrinks the picture into memory if this app may be pictured; either way the bitmap is let go. */
    private fun keepPicture() {
        val bitmap = shot ?: return
        shot = null
        if (!ScreenPictureRules.allowed(app, context.packageName)) return
        val jpeg = ScreenPictureRules.encode(bitmap) ?: return
        ScreenContexts.setPicture(ScreenPicture(jpeg, appLabel.ifBlank { app.orEmpty() }, System.currentTimeMillis()))
    }

    private fun readText(structure: AssistStructure): ScreenText? = try {
        val app = structure.activityComponent
        ScreenTextRules.from(app?.packageName, context.packageName, AssistNode.label(context, app), AssistNode.roots(structure), System.currentTimeMillis())
    } catch (e: RuntimeException) {
        Log.w(TAG, "screen text not read", e)
        null
    }

    /** Android tidies its own windows away, on some phones when the held Home key is let go. Nothing of this press shows yet, so the sheet opens now instead of never. */
    override fun onCloseSystemDialogs() = if (press == Press.Waiting) open() else super.onCloseSystemDialogs()

    /** Back, or the lock screen, calls the press off. */
    override fun onBackPressed() {
        press = Press.Over
        super.onBackPressed()
    }

    override fun onLockscreenShown() {
        press = Press.Over
        super.onLockscreenShown()
    }

    override fun onHide() {
        handler.removeCallbacks(openAfterWait)
        super.onHide()
        if (press == Press.Waiting) showAgain()
    }

    override fun onDestroy() {
        press = Press.Over
        handler.removeCallbacks(openAfterWait)
        super.onDestroy()
    }

    private fun open() {
        if (press != Press.Waiting) return
        press = Press.Opened
        handler.removeCallbacks(openAfterWait)
        keepPicture()
        val intent = VoiceActivity.intent(context)
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) startAssistantActivity(intent) else context.startActivity(intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        } catch (e: IllegalStateException) {
            Log.w(TAG, "the session was put away before the sheet opened: $e")
            return showAgain()
        }
        hide()
    }

    /** Asks Android, once per press, to show this session again; [onShow] then opens the sheet with no wait. */
    private fun showAgain() {
        press = Press.Over
        if (again) return
        again = true
        try {
            show(Bundle().apply { putBoolean(AGAIN, true) }, 0)
        } catch (e: IllegalStateException) {
            Log.w(TAG, "the session is gone: $e")
        }
    }

    internal companion object {
        private const val AGAIN = "again"

        /** Android sends the assist data within a few hundred milliseconds; this is how long the sheet waits before opening without it. */
        const val CONTEXT_WAIT_MS = 1_500L
    }
}

/**
 * An assistant must name a recognition service, and some phones then make it the default speech recogniser. So
 * this one really recognises, with the same on-device model, and other apps' dictation keeps working and stays on
 * the phone. Android lets only callers that hold the microphone permission in (RecognitionService checks it); they
 * get their own words back and nothing else. While the voice sheet holds the microphone they get "busy". It is turned on only
 * from Android 12 (res/values-v31/bools.xml): before that Android did not check that the caller may use the microphone at that
 * moment, so an app in the background could have listened through this one.
 */
class OnDeviceRecognitionService : RecognitionService() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private var job: Job? = null
    @Volatile private var hearing = AtomicBoolean(true)

    override fun onStartListening(recognizerIntent: Intent?, listener: Callback?) {
        val caller = listener ?: return
        job?.cancel()
        if (!VoiceModels(this).ready()) return tell(caller) { it.error(NO_MODELS) }
        val ears = VoiceEngines.ears(applicationContext)
        val stop = AtomicBoolean(false).also { hearing = it }
        // HQ Keys asks for dictation: wait through pauses and end on stop, as the message box does.
        val dictating = recognizerIntent?.getBooleanExtra(EXTRA_DICTATE, false) == true
        job = scope.launch {
            try {
                // No loading first: [Ears.hear] opens the microphone and keeps what is said while the model loads, so the
                // keyboard listens at once even when the model was let go.
                val text = ears.hear(
                    stop,
                    wait = false,
                    patient = dictating,
                    patience = if (dictating) Patience.Typing else Patience.Default,
                    onRecording = { tell(caller) { it.readyForSpeech(Bundle()) } },
                    onPartial = { partial -> tell(caller) { it.partialResults(results(partial)) } },
                )
                tell(caller) { if (text.isBlank()) it.error(SpeechRecognizer.ERROR_NO_MATCH) else it.results(results(text)) }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Ears.Busy) {
                tell(caller) { it.error(SpeechRecognizer.ERROR_RECOGNIZER_BUSY) }
            } catch (e: Exception) {
                Log.w(TAG, "dictation for another app failed", e)
                tell(caller) { it.error(SpeechRecognizer.ERROR_CLIENT) }
            } finally {
                // With HQ's own screen away, the model goes again after a while.
                VoiceEngines.speechReady(applicationContext).left()
            }
        }
    }

    /** Ends this service's own request only; the voice sheet's listening is never touched from here. */
    override fun onStopListening(listener: Callback?) = hearing.set(true)

    override fun onCancel(listener: Callback?) {
        job?.cancel()
        hearing.set(true)
    }

    override fun onDestroy() {
        scope.cancel()
        super.onDestroy()
    }

    private fun results(text: String) = Bundle().apply { putStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION, arrayListOf(text)) }

    /** The caller may have gone away; that ends its request and nothing else. */
    private fun tell(caller: Callback, call: (Callback) -> Unit) {
        try {
            call(caller)
        } catch (e: RemoteException) {
            Log.w(TAG, "recognition caller left: $e")
        }
    }

    private companion object {
        const val EXTRA_DICTATE = "online.agenthq.extra.DICTATE"
        /** Before the owner has downloaded the models there is nothing to recognise with. */
        val NO_MODELS = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) SpeechRecognizer.ERROR_LANGUAGE_UNAVAILABLE else SpeechRecognizer.ERROR_CLIENT
    }
}

private const val TAG = "HqVoice"
