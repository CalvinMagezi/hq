package example.hq.spike.update

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

/** Whether the app's screen is in front. Android's install confirm is started only then; otherwise a notice carries it. */
object AppVisibility {
    private val shown = MutableStateFlow(false)

    /**
     * When the screen last left sight (the start of this process until it first shows). An update installs by itself only
     * after the app has been away for a while, so switching to another app for a moment never ends in a restart.
     */
    @Volatile var hiddenSince: Long = System.currentTimeMillis()
        private set

    /** True from the shell's onStart to its onStop. */
    var visible: Boolean
        get() = shown.value
        set(value) {
            if (!value && shown.value) hiddenSince = System.currentTimeMillis()
            shown.value = value
        }

    /** The same fact as a flow, for loops that should run only while the screen is in front (see [example.hq.spike.data.pollWhileShown]). */
    val onScreen: StateFlow<Boolean> = shown

    @Volatile var inChat: Boolean = false
}
