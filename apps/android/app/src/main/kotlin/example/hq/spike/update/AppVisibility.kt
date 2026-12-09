package example.hq.spike.update

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

/** Whether the app's screen is in front. Android's install confirm is started only then; otherwise a notice carries it. */
object AppVisibility {
    private val shown = MutableStateFlow(false)

    /** True from the shell's onStart to its onStop. */
    var visible: Boolean
        get() = shown.value
        set(value) { shown.value = value }

    /** The same fact as a flow, for loops that should run only while the screen is in front (see [example.hq.spike.data.pollWhileShown]). */
    val onScreen: StateFlow<Boolean> = shown

    @Volatile var inChat: Boolean = false
}
