package example.hq.spike.update

import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged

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

    /** True while the Talk screen is in front: HQ's answers are spoken there, so no reply notice interrupts them. */
    @Volatile var talking: Boolean = false

    /** What a presence frame calls the main chat. A topic's own chat goes by its thread id. */
    const val MAIN_CHAT = "main"

    private val chat = MutableStateFlow<String?>(null)

    /** The chat the shell shows ([MAIN_CHAT] or a topic chat's thread), whether or not the app is in front; null on every other place. */
    var shownChat: String?
        get() = chat.value
        set(value) { chat.value = value }

    val inChat: Boolean get() = chat.value != null

    /** The chat the owner has in front of them now: null while the app is away or shows another place. */
    val chatInFront: Flow<String?> = combine(shown, chat) { front, id -> id.takeIf { front } }.distinctUntilChanged()
}
