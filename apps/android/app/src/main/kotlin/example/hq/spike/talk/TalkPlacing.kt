package example.hq.spike.talk

import android.content.Context
import android.util.Log
import example.hq.spike.download.DlState
import example.hq.spike.download.Downloads
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch

/**
 * Puts the talk's downloaded parts in place: one job for the whole app, so it goes on when the talk screen is left, two screens never
 * wait on each other, and any screen can say how far it is. The speech model is an archive, minutes of work for a budget phone.
 */
object TalkPlacing {
    sealed interface State {
        data object Idle : State
        data class On(val percent: Int) : State
        /** What arrived is still in its archive: most likely the phone is out of room. */
        data object Failed : State
    }

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val flow = MutableStateFlow<State>(State.Idle)
    val state: StateFlow<State> = flow
    private var job: Job? = null
    private var listening = false

    /** At the hub's start: whatever arrives is put in place whether or not a screen is open, and so is what an earlier run left. */
    @Synchronized fun listen(context: Context) {
        if (listening) return
        listening = true
        val app = context.applicationContext
        Downloads.listen { item, s -> if (item.id in TalkParts.IDS && s is DlState.Done) start(app) }
        start(app)
    }

    /** Starts the job, or answers the one that is running. */
    @Synchronized fun start(context: Context): Job {
        job?.takeIf { it.isActive }?.let { return it }
        val app = context.applicationContext
        return scope.launch { place(TalkParts(app)) }.also { job = it }
    }

    /** Waits until everything that has arrived is in place, or could not be. */
    suspend fun run(context: Context) {
        start(context).join()
        // The one that was running may have looked before the last part came.
        if (flow.value != State.Failed && TalkParts(context.applicationContext).arrived()) start(context).join()
    }

    private fun place(parts: TalkParts) {
        if (parts.packed()) flow.value = State.On(0)
        try {
            parts.finish { share -> flow.value = State.On((share * 100).toInt()) }
        } catch (e: RuntimeException) {
            Log.w("HqTalk", "a part was not put in place", e)
        }
        flow.value = if (parts.arrived()) State.Failed else State.Idle
    }
}
