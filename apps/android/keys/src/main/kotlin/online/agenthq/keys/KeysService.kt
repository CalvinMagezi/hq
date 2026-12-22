package online.agenthq.keys

import android.content.Intent
import android.inputmethodservice.InputMethodService
import android.os.SystemClock
import android.text.InputType
import android.view.HapticFeedbackConstants
import android.view.KeyEvent
import android.view.View
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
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

class KeysService : InputMethodService(), SavedStateRegistryOwner {
    override val lifecycle = LifecycleRegistry(this)
    private val stateController = SavedStateRegistryController.create(this)
    override val savedStateRegistry get() = stateController.savedStateRegistry

    private var layout by mutableStateOf(KeyboardLayout())
    private var strip by mutableStateOf(Strip.Off)

    // Held in memory only, for the word just fixed and the word the person took back. Never stored.
    private var fieldAllowed = false
    private var lastAuto: AutoCorrection? = null
    private var rejected: String? = null
    private var lastShiftAt = 0L
    private var lastSpaceAt = 0L
    private var suggested: Pair<String, Suggestions>? = null

    private var clips by mutableStateOf<List<Clip>?>(null)
    private var offeredClip by mutableStateOf<Clip?>(null)
    private var clipboard: ClipboardKeeper? = null
    private var voice by mutableStateOf<VoiceState>(VoiceState.Off)
    private var micShown by mutableStateOf(true)
    private val dictator by lazy { Dictator(this, { currentInputConnection }, { voice = it }) }
    private val clipActions = ClipActions(::paste, { clipboard?.togglePin(it.text) }, { clipboard?.remove(it.text) }, { clipboard?.clear() }, { clips = null })
    private val dictionary by lazy { WordDictionary(resources) { refreshSuggestions() } }
    // Until the word list is in, every word looks unknown, so nothing is learned before then.
    private val personal = Personal { dictionary.current()?.index?.contains(it) == true }
    private var learns = false
    private var forgotten = 0

    override fun onCreate() {
        super.onCreate()
        // Compose needs view tree owners in the IME window. The registry is never saved.
        stateController.performAttach()
        stateController.performRestore(null)
        lifecycle.currentState = Lifecycle.State.RESUMED
        clipboard = ClipboardKeeper(this, ::inPasswordField, ::refreshClips)
        forgotten = PersonalStore.forgotten
        PersonalStore.load(this, personal)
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
                val mic = MicKey(micShown, voice, ::tapMic)
                KeyboardView(layout, strip, { haptic(this) }, ::press, ::repeatDelete, ::pick, panel, mic)
            }
        }
    }

    override fun onStartInput(attribute: EditorInfo?, restarting: Boolean) {
        super.onStartInput(attribute, restarting)
        if (!restarting) layout = KeyboardLayout()
        fieldAllowed = suggestionsAllowed(attribute?.inputType ?: InputType.TYPE_NULL)
        lastAuto = null
        rejected = null
        lastShiftAt = 0L
        lastSpaceAt = 0L
        clips = null
        // Apps ask for no learning in private windows.
        learns = fieldAllowed && (attribute?.imeOptions ?: 0) and EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING == 0
        if (forgotten != PersonalStore.forgotten) {
            forgotten = PersonalStore.forgotten
            personal.forget()
            suggested = null
        }
        micShown = !isPassword(attribute?.inputType ?: InputType.TYPE_NULL)
        // Some apps restart input while words are still arriving from the mic.
        if (!dictator.active) voice = VoiceState.Off
        clipboard?.catchUp()
        refreshState()
    }

    override fun onFinishInput() {
        // Not after a "forget": what is in memory is from before it.
        if (learns && forgotten == PersonalStore.forgotten) PersonalStore.save(this, personal)
        learns = false
        dictator.cancel()
        super.onFinishInput()
        fieldAllowed = false
        lastAuto = null
        rejected = null
        suggested = null
        strip = Strip.Off
        clips = null
    }

    // The keyboard going away ends the listening: nothing should hear with no keys on screen.
    override fun onWindowHidden() {
        dictator.cancel()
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

    private fun inPasswordField(): Boolean =
        currentInputStarted && isPassword(currentInputEditorInfo?.inputType ?: InputType.TYPE_NULL)

    private fun openClipboard() {
        clipboard?.catchUp()
        clips = clipboard?.list().orEmpty()
    }

    private fun refreshClips() {
        offeredClip = clipboard?.fresh()
        if (clips != null) clips = clipboard?.list().orEmpty()
    }

    private fun paste(clip: Clip) {
        currentInputConnection?.commitText(clip.text, 1)
        clips = null
        offeredClip = null
        lastAuto = null
        refreshState()
    }

    override fun onUpdateSelection(
        oldSelStart: Int, oldSelEnd: Int, newSelStart: Int, newSelEnd: Int,
        candidatesStart: Int, candidatesEnd: Int,
    ) {
        super.onUpdateSelection(oldSelStart, oldSelEnd, newSelStart, newSelEnd, candidatesStart, candidatesEnd)
        // A forwarded backspace can move the cursor after the immediate refresh.
        if (oldSelStart != newSelStart || oldSelEnd != newSelEnd) refreshState()
    }

    // Keep the editor in the client app even in landscape.
    override fun onEvaluateFullscreenMode() = false

    private fun haptic(view: View) {
        view.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
    }

    private fun press(position: KeyPosition) {
        val key = layout.rows().getOrNull(position.row)?.getOrNull(position.column) ?: return
        val started = System.nanoTime()
        handleKey(key)
        KeyTimings.add((System.nanoTime() - started) / 1_000)
    }

    private fun handleKey(key: Key) {
        // Typing takes over from the mic, and the offer of a paste makes way.
        dictator.cancel()
        voice = VoiceState.Off
        offeredClip = null
        val now = SystemClock.uptimeMillis()
        val doubleTap = key.action == KeyAction.SHIFT && now - lastShiftAt < DOUBLE_TAP_MS
        lastShiftAt = if (key.action == KeyAction.SHIFT && !doubleTap) now else 0L
        val secondSpace = key.label == " " && now - lastSpaceAt < DOUBLE_SPACE_MS
        lastSpaceAt = if (key.label == " " && !secondSpace) now else 0L
        layout = layout.after(key, doubleTap)
        when (key.action) {
            KeyAction.TEXT -> {
                val connection = currentInputConnection ?: return
                if (secondSpace && fullStop(connection)) return
                val separator = key.label.singleOrNull()?.takeIf(::endsWord)
                val fixed = if (separator != null) autoCorrect(connection) else null
                lastAuto = null
                if (connection.commitText(key.label, 1)) {
                    lastAuto = if (fixed != null && separator != null) fixed.copy(separator = separator) else null
                    if (separator != null) learn(connection)
                    refreshState()
                }
            }
            KeyAction.BACKSPACE -> {
                val fixed = lastAuto
                lastAuto = null
                if (fixed == null || !revert(fixed)) sendDownUpKeyEvents(KeyEvent.KEYCODE_DEL)
                refreshState()
            }
            KeyAction.ENTER -> {
                val connection = currentInputConnection ?: return
                autoCorrect(connection)
                lastAuto = null
                learn(connection, separated = false)
                pressEnter(connection)
                refreshState()
            }
            KeyAction.SWITCH_PAGE -> if (!layout.symbols) refreshState()
            KeyAction.SHIFT -> Unit
        }
    }

    /** The next delete while backspace is held down. */
    private fun repeatDelete(repeat: Repeat) {
        lastAuto = null
        val connection = currentInputConnection ?: return
        // A selection is deleted by the key event; counting back from the cursor would miss it.
        val length = if (repeat.wholeWord && connection.getSelectedText(0).isNullOrEmpty()) {
            connection.getTextBeforeCursor(LOOKBACK, 0)?.let(::wordDeleteLength) ?: 0
        } else {
            0
        }
        if (length > 0) connection.deleteSurroundingText(length, 0) else sendDownUpKeyEvents(KeyEvent.KEYCODE_DEL)
        refreshState()
    }

    // "word " and another space gives "word. ". A backspace right after puts the two spaces back.
    private fun fullStop(connection: InputConnection): Boolean {
        if (!fieldAllowed) return false
        val before = connection.getTextBeforeCursor(2, 0) ?: return false
        if (!endsSentenceOnSecondSpace(before)) return false
        replaceWord(connection, 1, ". ")
        lastAuto = AutoCorrection("  ", ".", ' ')
        refreshState()
        return true
    }

    private fun refreshState() {
        refreshShift()
        refreshSuggestions()
    }

    private fun wordBeforeCursor(connection: InputConnection): TypedWord? =
        connection.getTextBeforeCursor(LOOKBACK, 0)?.let(::typedWordBefore)

    private fun refreshSuggestions() {
        if (!fieldAllowed) {
            strip = Strip.Off
            return
        }
        // The first call starts the background load; until it lands the strip is empty.
        val words = dictionary.current()
        val word = if (words != null) currentInputConnection?.let(::wordBeforeCursor) else null
        if (word?.text != rejected) rejected = null
        val found = if (word != null && words != null) suggestionsFor(word, words) else Suggestions.None
        val candidates = found.candidates.ifEmpty { if (word == null) nextWords() else emptyList() }
        strip = Strip(visible = true, candidates = candidates, autoCorrect = found.autoCorrect.takeIf { word?.text != rejected })
    }

    // What usually follows the word just typed, offered before the next one is started.
    private fun nextWords(): List<Candidate> {
        val before = currentInputConnection?.getTextBeforeCursor(LOOKBACK, 0) ?: return emptyList()
        val previous = previousWord(before) ?: return emptyList()
        return personal.next(previous, 3).map { Candidate(it, typed = false, next = true) }
    }

    // A key press and the cursor report that follows it ask about the same word, so it is looked up once.
    private fun suggestionsFor(word: TypedWord, words: WordDictionary.Loaded): Suggestions {
        val key = "${word.atSentenceStart}:${word.text}"
        suggested?.let { (asked, answer) -> if (asked == key) return answer }
        return suggest(word, words.index, words.completions, personal).also { suggested = key to it }
    }

    // Replaces the word before the cursor with its clear correction, if it has one. Run before a
    // separator is committed. Returns what it did so a backspace can take it back.
    private fun autoCorrect(connection: InputConnection): AutoCorrection? {
        if (!fieldAllowed) return null
        val words = dictionary.current() ?: return null
        val word = wordBeforeCursor(connection) ?: return null
        if (word.text == rejected) return null
        val fix = suggestionsFor(word, words).autoCorrect ?: return null
        replaceWord(connection, word.text.length, fix)
        return AutoCorrection(word.text, fix, ' ')
    }

    // Backspace right after an autocorrection puts the typed word back, without its separator.
    private fun revert(fixed: AutoCorrection): Boolean {
        val connection = currentInputConnection ?: return false
        val written = fixed.corrected + fixed.separator
        if (connection.getTextBeforeCursor(written.length, 0)?.toString() != written) return false
        replaceWord(connection, written.length, fixed.typed)
        rejected = fixed.typed
        // Two spaces taken back are not a word.
        if (learns) personal.keep(fixed.typed.trim(), midSentence = false)
        suggested = null
        return true
    }

    /** Takes note of the word just finished. [separated] when its space or mark is already in the box. */
    private fun learn(connection: InputConnection, separated: Boolean = true) {
        if (!learns || dictionary.current() == null) return
        var before = connection.getTextBeforeCursor(LOOKBACK, 0)?.toString() ?: return
        if (separated) before = before.dropLast(1)
        val (word, start) = lastWord(before) ?: return
        val typed = typedWordBefore(before)
        val previous = previousWord(before.substring(0, start))
        personal.learn(previous, word, midSentence = typed?.atSentenceStart == false)
        suggested = null
    }

    private fun pick(candidate: Candidate) {
        val connection = currentInputConnection ?: return
        if (candidate.next) {
            connection.commitText(candidate.text + " ", 1)
        } else {
            val word = wordBeforeCursor(connection) ?: return
            replaceWord(connection, word.text.length, candidate.text + " ")
            if (candidate.typed && learns) {
                personal.keep(word.text, midSentence = !word.atSentenceStart)
                suggested = null
            }
        }
        learn(connection)
        lastAuto = null
        rejected = null
        refreshState()
    }

    private fun replaceWord(connection: InputConnection, length: Int, with: String) {
        connection.beginBatchEdit()
        connection.deleteSurroundingText(length, 0)
        connection.commitText(with, 1)
        connection.endBatchEdit()
    }

    private fun refreshShift() {
        if (layout.symbols || layout.capsLock) return
        val modes = requestedCapsMode(currentInputEditorInfo?.inputType ?: InputType.TYPE_NULL)
        // Android can report CAP_MODE_WORDS at a paragraph start for a sentence-caps request.
        val shifted = modes != 0 && (currentInputConnection?.getCursorCapsMode(modes) ?: 0) != 0
        layout = layout.copy(shifted = shifted)
    }

    // Honor the editor's own action (send, search, go) and fall back to a newline.
    private fun pressEnter(connection: InputConnection) {
        val options = currentInputEditorInfo?.imeOptions ?: 0
        val action = options and EditorInfo.IME_MASK_ACTION
        val multiLine = (currentInputEditorInfo?.inputType ?: 0) and InputType.TYPE_TEXT_FLAG_MULTI_LINE != 0
        val noEnterAction = options and EditorInfo.IME_FLAG_NO_ENTER_ACTION != 0
        val isPlainNewline = action == EditorInfo.IME_ACTION_NONE || action == EditorInfo.IME_ACTION_UNSPECIFIED
        if (isPlainNewline || (multiLine && noEnterAction)) sendKeyChar('\n') else connection.performEditorAction(action)
    }

    override fun onDestroy() {
        dictator.cancel()
        clipboard?.release()
        dictionary.release()
        lifecycle.currentState = Lifecycle.State.DESTROYED
        super.onDestroy()
    }
}

private const val DOUBLE_TAP_MS = 350L
private const val DOUBLE_SPACE_MS = 1_100L

private data class AutoCorrection(val typed: String, val corrected: String, val separator: Char)
