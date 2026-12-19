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
            setContent { KeyboardView(layout) { key -> handleKey(this, key) } }
        }
    }

    override fun onStartInput(attribute: EditorInfo?, restarting: Boolean) {
        super.onStartInput(attribute, restarting)
        if (!restarting) layout = KeyboardLayout()
        refreshShift()
    }

    override fun onUpdateSelection(
        oldSelStart: Int, oldSelEnd: Int, newSelStart: Int, newSelEnd: Int,
        candidatesStart: Int, candidatesEnd: Int,
    ) {
        super.onUpdateSelection(oldSelStart, oldSelEnd, newSelStart, newSelEnd, candidatesStart, candidatesEnd)
        // A forwarded backspace can move the cursor after the immediate refresh.
        if (oldSelStart != newSelStart || oldSelEnd != newSelEnd) refreshShift()
    }

    // Keep the editor in the client app even in landscape.
    override fun onEvaluateFullscreenMode() = false

    private fun handleKey(view: View, key: Key) {
        view.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
        layout = layout.after(key)
        when (key.action) {
            KeyAction.TEXT -> if (currentInputConnection?.commitText(key.label, 1) == true) refreshShift()
            KeyAction.BACKSPACE -> {
                sendDownUpKeyEvents(KeyEvent.KEYCODE_DEL)
                refreshShift()
            }
            KeyAction.ENTER -> {
                val connection = currentInputConnection ?: return
                pressEnter(connection)
                refreshShift()
            }
            KeyAction.HIDE -> requestHideSelf(0)
            KeyAction.SWITCH_PAGE -> if (!layout.symbols) refreshShift()
            KeyAction.SHIFT -> Unit
        }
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
        lifecycle.currentState = Lifecycle.State.DESTROYED
        super.onDestroy()
    }
}
