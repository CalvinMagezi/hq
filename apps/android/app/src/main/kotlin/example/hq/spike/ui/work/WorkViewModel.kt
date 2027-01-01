package example.hq.spike.ui.work

import android.app.Application
import android.os.SystemClock
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import example.hq.spike.data.AFTER_RETURN_MS
import example.hq.spike.data.GoalRow
import example.hq.spike.data.HqServices
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.Watched
import example.hq.spike.data.WorkItem
import example.hq.spike.data.goals
import example.hq.spike.data.pollWhileShown
import example.hq.spike.data.stopWatched
import example.hq.spike.data.watching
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
    /** What HQ is watching and running by itself. Empty from an HQ that has no such list. */
    val watched: List<Watched> = emptyList(),
    /** The last Stop did not take. */
    val stopFailed: Boolean = false,
    /** The goals in hand. Empty from an HQ that has none to give. */
    val goals: List<GoalRow> = emptyList(),
)

private const val LOOKING_MS = 3_000L

/** A goal moves slowly, and its page has its own faster reading. */
private const val GOALS_EVERY_MS = 15_000L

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
    private var goalsReadAt = 0L

    init {
        viewModelScope.launch { pollWhileShown(LOOKING_MS, onReturnAfterMs = AFTER_RETURN_MS) { if (!frozen && (looking || watching || ticks++ % QUIET_EVERY == 0)) refresh() } }
    }

    suspend fun refresh() {
        try {
            val items = client.work()
            _state.update { it.copy(items = items, loaded = true, failed = false) }
        } catch (e: HqUnavailable) {
            _state.update { it.copy(failed = true) }
            return
        }
        // Only for the screen: the count on the tab is of jobs and helpers.
        if (!looking) return
        refreshGoals()
        try {
            val watched = client.watching()
            _state.update { it.copy(watched = watched) }
        } catch (e: HqUnavailable) {
            // An older HQ, or a dropped read: what was shown stays.
        }
    }

    private suspend fun refreshGoals() {
        val now = SystemClock.elapsedRealtime()
        if (goalsReadAt != 0L && now - goalsReadAt < GOALS_EVERY_MS) return
        try {
            val goals = client.goals()
            goalsReadAt = now
            _state.update { it.copy(goals = goals) }
        } catch (e: HqUnavailable) {
            // An older HQ, or a dropped read: what was shown stays.
        }
    }

    fun stop(item: Watched) {
        viewModelScope.launch {
            val done = try {
                client.stopWatched(item)
                true
            } catch (e: HqUnavailable) {
                false
            }
            _state.update { s -> s.copy(watched = if (done) s.watched - item else s.watched, stopFailed = !done) }
            refresh()
        }
    }

    /** A fixed state for pictures and tests. */
    fun freeze(fixed: WorkUi) {
        frozen = true
        _state.value = fixed
    }
}
