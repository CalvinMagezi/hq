package online.agenthq.keys

import android.inputmethodservice.InputMethodService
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
    private val dictionary by lazy { WordDictionary(resources) { refreshSuggestions() } }

    override fun onCreate() {
        super.onCreate()
        // Compose needs view tree owners in the IME window. The registry is never saved.
        stateController.performAttach()
        stateController.performRestore(null)
        lifecycle.currentState = Lifecycle.State.RESUMED
    }

    override fun onCreateInputView(): View {
        window?.window?.decorView?.apply {
            setViewTreeLifecycleOwner(this@KeysService)
            setViewTreeSavedStateRegistryOwner(this@KeysService)
        }
        return ComposeView(this).apply {
            setViewCompositionStrategy(ViewCompositionStrategy.DisposeOnDetachedFromWindow)
            setContent { KeyboardView(layout, strip, { key -> handleKey(this, key) }, ::pick) }
        }
    }

    override fun onStartInput(attribute: EditorInfo?, restarting: Boolean) {
        super.onStartInput(attribute, restarting)
        if (!restarting) layout = KeyboardLayout()
        fieldAllowed = suggestionsAllowed(attribute?.inputType ?: InputType.TYPE_NULL)
        lastAuto = null
        rejected = null
        refreshState()
    }

    override fun onFinishInput() {
        super.onFinishInput()
        fieldAllowed = false
        lastAuto = null
        rejected = null
        strip = Strip.Off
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

    private fun handleKey(view: View, key: Key) {
        view.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
        layout = layout.after(key)
        when (key.action) {
            KeyAction.TEXT -> {
                val connection = currentInputConnection ?: return
                val separator = key.label.singleOrNull()?.takeIf(::endsWord)
                val fixed = if (separator != null) autoCorrect(connection) else null
                lastAuto = null
                if (connection.commitText(key.label, 1)) {
                    lastAuto = if (fixed != null && separator != null) fixed.copy(separator = separator) else null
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
                pressEnter(connection)
                refreshState()
            }
            KeyAction.HIDE -> requestHideSelf(0)
            KeyAction.SWITCH_PAGE -> if (!layout.symbols) refreshState()
            KeyAction.SHIFT -> Unit
        }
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
        val index = dictionary.current()
        val word = if (index != null) currentInputConnection?.let(::wordBeforeCursor) else null
        if (word?.text != rejected) rejected = null
        strip = Strip(visible = true, candidates = if (word != null && index != null) suggest(word, index).candidates else emptyList())
    }

    // Replaces the word before the cursor with its clear correction, if it has one. Run before a
    // separator is committed. Returns what it did so a backspace can take it back.
    private fun autoCorrect(connection: InputConnection): AutoCorrection? {
        if (!fieldAllowed) return null
        val index = dictionary.current() ?: return null
        val word = wordBeforeCursor(connection) ?: return null
        if (word.text == rejected) return null
        val fix = suggest(word, index).autoCorrect ?: return null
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
        return true
    }

    private fun pick(candidate: Candidate) {
        val connection = currentInputConnection ?: return
        val word = wordBeforeCursor(connection) ?: return
        replaceWord(connection, word.text.length, candidate.text + " ")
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
        if (layout.symbols) return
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
        dictionary.release()
        lifecycle.currentState = Lifecycle.State.DESTROYED
        super.onDestroy()
    }
}

private data class AutoCorrection(val typed: String, val corrected: String, val separator: Char)
