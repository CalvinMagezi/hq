package online.agenthq.keys

import android.content.ActivityNotFoundException
import android.content.Intent
import android.inputmethodservice.InputMethodService
import android.os.SystemClock
import android.text.InputType
import android.view.HapticFeedbackConstants
import android.view.View
import android.view.inputmethod.EditorInfo
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.ComposeView
import androidx.compose.ui.platform.ViewCompositionStrategy
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleRegistry
import androidx.lifecycle.setViewTreeLifecycleOwner
import androidx.savedstate.SavedStateRegistryController
import androidx.savedstate.SavedStateRegistryOwner
import androidx.savedstate.setViewTreeSavedStateRegistryOwner

/** The keyboard as Android sees it. What keys do is in [Typist]; this ties it to the window, the clipboard and the mic. */
class KeysService : InputMethodService(), SavedStateRegistryOwner {
    override val lifecycle = LifecycleRegistry(this)
    private val stateController = SavedStateRegistryController.create(this)
    override val savedStateRegistry get() = stateController.savedStateRegistry

    private val dictionary: WordDictionary by lazy { WordDictionary(resources) { typist.wordsChanged() } }
    private val store: PersonalStore by lazy { PersonalStore(this) }
    // Null until what was learned has been read. Until the word list is in, every word looks unknown, so nothing
    // is learned before then either.
    private var personal: Personal? = null
    private val typist: Typist = Typist({ currentInputConnection }, ::sendDownUpKeyEvents, { dictionary.current() }, { personal }, { dictionary.english })

    private var clips by mutableStateOf<List<Clip>?>(null)
    private var offeredClip by mutableStateOf<Clip?>(null)
    private var clipboard: ClipboardKeeper? = null
    private var voice by mutableStateOf<VoiceState>(VoiceState.Off)
    private var micShown by mutableStateOf(true)
    private val dictator by lazy { Dictator(this, { currentInputConnection }, ::voiceChanged) }
    private val clipActions = ClipActions(::paste, { clipboard?.togglePin(it.text) }, { clipboard?.remove(it.text) }, { clipboard?.clear() }, { clips = null })

    override fun onCreate() {
        super.onCreate()
        // Compose needs view tree owners in the IME window. The registry is never saved.
        stateController.performAttach()
        stateController.performRestore(null)
        lifecycle.currentState = Lifecycle.State.RESUMED
        clipboard = ClipboardKeeper(this, ::inPasswordField, ::refreshClips)
        readPersonal()
    }

    private fun readPersonal() {
        personal = null
        store.load({ word -> dictionary.current()?.index?.contains(word) == true }) {
            personal = it
            typist.wordsChanged()
        }
    }

    override fun onCreateInputView(): View {
        window?.window?.decorView?.apply {
            setViewTreeLifecycleOwner(this@KeysService)
            setViewTreeSavedStateRegistryOwner(this@KeysService)
        }
        return ComposeView(this).apply {
            setViewCompositionStrategy(ViewCompositionStrategy.DisposeOnDetachedFromWindow)
            setContent {
                val panel = ClipPanel(clips, offeredClip, ::openClipboard, clipActions)
                val mic = MicKey(micShown, voice, ::tapMic, ::openVoiceSetup)
                // No sliding in a password field: the cursor's way is found by reading the text, and that is never read.
                val cursor = if (micShown) CursorSlide({ step -> slide(this, step) }) else CursorSlide.None
                KeyboardView(typist.layout, { typist.strip }, { haptic(this) }, ::press, ::repeatDelete, typist::pick, panel, mic, cursor)
            }
        }
    }

    override fun onStartInput(attribute: EditorInfo?, restarting: Boolean) {
        super.onStartInput(attribute, restarting)
        typist.open(
            attribute, restarting,
            compact = resources.configuration.screenHeightDp < COMPACT_BELOW_DP,
            tablet = resources.configuration.smallestScreenWidthDp >= TABLET_FROM_DP,
        )
        clips = null
        if (store.outdated) readPersonal()
        micShown = !isPassword(attribute?.inputType ?: InputType.TYPE_NULL)
        // Some apps restart input while words are still arriving from the mic.
        if (!dictator.active) voice = VoiceState.Off
    }

    // Android starts input for every window that comes up. What costs something waits until the keys are on screen.
    override fun onStartInputView(editorInfo: EditorInfo?, restarting: Boolean) {
        super.onStartInputView(editorInfo, restarting)
        clipboard?.catchUp()
        typist.refresh()
    }

    // Also when the keys are only put away: Android may end the keyboard before the box is left.
    override fun onFinishInputView(finishingInput: Boolean) {
        if (typist.learns) personal?.let(store::save)
        super.onFinishInputView(finishingInput)
    }

    override fun onFinishInput() {
        dictator.drop()
        super.onFinishInput()
        typist.close()
        clips = null
    }

    // The keyboard going away ends the listening: nothing should hear with no keys on screen.
    override fun onWindowHidden() {
        dictator.drop()
        super.onWindowHidden()
    }

    private fun tapMic() {
        clips = null
        when {
            dictator.active -> dictator.stop()
            !dictator.allowed() -> startActivity(
                Intent(this, KeysSettingsActivity::class.java).putExtra(KeysSettingsActivity.ASK_MIC, true)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
            )
            else -> dictator.start()
        }
    }

    private fun openVoiceSetup() {
        voice = VoiceState.Off
        try {
            startActivity(voiceSetupIntent())
        } catch (e: ActivityNotFoundException) {
            // An HQ app from before that screen.
            voice = VoiceState.Problem(R.string.voice_needs_hq)
        }
    }

    private fun voiceChanged(state: VoiceState) {
        voice = state
        if (!dictator.active) typist.textChanged()
    }

    private fun inPasswordField(): Boolean =
        currentInputStarted && isPassword(currentInputEditorInfo?.inputType ?: InputType.TYPE_NULL)

    private fun openClipboard() {
        // A paste would land on top of the words still being heard.
        dictator.cancel()
        voice = VoiceState.Off
        clipboard?.catchUp()
        clips = clipboard?.list().orEmpty()
    }

    private fun refreshClips() {
        offeredClip = clipboard?.fresh()
        if (clips != null) clips = clipboard?.list().orEmpty()
    }

    private fun paste(clip: Clip) {
        typist.paste(clip.text)
        clipboard?.pasted(clip)
        clips = null
        offeredClip = null
    }

    override fun onUpdateSelection(
        oldSelStart: Int, oldSelEnd: Int, newSelStart: Int, newSelEnd: Int,
        candidatesStart: Int, candidatesEnd: Int,
    ) {
        super.onUpdateSelection(oldSelStart, oldSelEnd, newSelStart, newSelEnd, candidatesStart, candidatesEnd)
        // The mic writes on its own; the suggestions are not showing while it does.
        if (!dictator.active) typist.moved(oldSelStart, newSelStart, newSelEnd)
    }

    // Keep the editor in the client app even in landscape.
    override fun onEvaluateFullscreenMode() = false

    private fun haptic(view: View) {
        view.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
    }

    private fun press(key: Key) {
        val started = System.nanoTime()
        val at = SystemClock.uptimeMillis()
        // The offer of a paste makes way.
        offeredClip = null
        // Shift and the page keys write nothing, so the mic goes on.
        if (key.action == KeyAction.SHIFT || key.action == KeyAction.SWITCH_PAGE) return typist.press(key, at)
        // Typing takes over from the mic, after the words still on their way.
        if (dictator.finishThen { typist.press(key, at) }) return
        voice = VoiceState.Off
        typist.press(key, at)
        KeyTimings.add((System.nanoTime() - started) / 1_000)
    }

    private fun repeatDelete(repeat: Repeat) {
        // A held backspace waits with the first one, or it would delete words that are still arriving.
        if (!dictator.active) typist.repeatDelete(repeat)
    }

    private fun slide(view: View, step: Int) {
        dictator.cancel()
        voice = VoiceState.Off
        view.performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
        typist.moveCursor(step)
    }

    override fun onDestroy() {
        dictator.drop()
        clipboard?.release()
        dictionary.release()
        store.release()
        lifecycle.currentState = Lifecycle.State.DESTROYED
        super.onDestroy()
    }
}

/** A window shorter than this is a phone on its side. */
private const val COMPACT_BELOW_DP = 480
/** A screen whose short side is at least this is a tablet. */
private const val TABLET_FROM_DP = 600
