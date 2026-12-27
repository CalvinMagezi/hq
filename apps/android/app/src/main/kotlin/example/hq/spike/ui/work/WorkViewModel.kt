package example.hq.spike.ui.work

import android.app.Application
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import example.hq.spike.data.AFTER_RETURN_MS
import example.hq.spike.data.HqServices
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.WorkItem
import example.hq.spike.data.pollWhileShown
import example.hq.spike.data.work
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

data class WorkUi(
    val items: List<WorkItem> = emptyList(),
    /** HQ has answered at least once. */
    val loaded: Boolean = false,
    /** The last read failed; what is shown is the one before. */
    val failed: Boolean = false,
)

private const val LOOKING_MS = 3_000L

/** With the screen closed only the count on the tab depends on it. */
private const val QUIET_EVERY = 5

class WorkViewModel(app: Application) : AndroidViewModel(app) {
    private val client = HqServices.get(app).client
    private val _state = MutableStateFlow(WorkUi())
    val state = _state.asStateFlow()

    /** The Work place is on view. */
    @Volatile var looking = false

    /** A job opened from it is on view. */
    @Volatile var watching = false

    private var frozen = false
    private var ticks = 0

    init {
        viewModelScope.launch { pollWhileShown(LOOKING_MS, onReturnAfterMs = AFTER_RETURN_MS) { if (!frozen && (looking || watching || ticks++ % QUIET_EVERY == 0)) refresh() } }
    }

    suspend fun refresh() {
        try {
            val items = client.work()
            _state.value = WorkUi(items, loaded = true)
        } catch (e: HqUnavailable) {
            _state.update { it.copy(failed = true) }
        }
    }

    /** A fixed state for pictures and tests. */
    fun freeze(fixed: WorkUi) {
        frozen = true
        _state.value = fixed
    }
}
