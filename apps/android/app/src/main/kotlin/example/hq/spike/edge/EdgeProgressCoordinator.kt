package example.hq.spike.edge

import android.content.Context
import example.hq.spike.data.ChatEvent
import example.hq.spike.data.EdgeDiffSummary
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.filterIsInstance
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/**
 * Purely event-driven coordinator for `hq-edge` sessions on Android (zero Kotlin polling).
 *
 * Consumes `edge:progress` frames from the local daemon WebSocket stream, updates the live
 * progress notification, caches structured diff summaries for the native Compose diff card, and
 * holds zero wake locks or foreground CPU timers (including during `waiting_ci`).
 */
class EdgeProgressCoordinator(
    private val context: Context,
    private val postNotification: (Context, ChatEvent.EdgeProgress) -> Unit = { c, ev ->
        EdgeProgressNotification.notify(c, ev)
    },
) {
    private val _sessions = MutableStateFlow<Map<String, ChatEvent.EdgeProgress>>(emptyMap())
    val sessions: StateFlow<Map<String, ChatEvent.EdgeProgress>> = _sessions

    /** Always 0: this coordinator never acquires a WakeLock in any phase, including `waiting_ci`. */
    val wakeLocksHeld: Int get() = 0

    /** Starts collecting live daemon events; zero timers or polling loops are created. */
    fun start(scope: CoroutineScope, events: Flow<ChatEvent>) {
        scope.launch {
            events.filterIsInstance<ChatEvent.EdgeProgress>().collect { ev ->
                onEvent(ev)
            }
        }
    }

    /** Processes one [ChatEvent.EdgeProgress] event and refreshes its notification. */
    fun onEvent(event: ChatEvent.EdgeProgress) {
        _sessions.update { current ->
            val previous = current[event.sessionId]
            val merged = if (event.diffSummary == null && previous?.diffSummary != null) {
                event.copy(diffSummary = previous.diffSummary)
            } else {
                event
            }
            current + (event.sessionId to merged)
        }
        postNotification(context, _sessions.value[event.sessionId] ?: event)
    }

    /** Latest cached diff summary for [sessionId], if received over the stream. */
    fun diffFor(sessionId: String): EdgeDiffSummary? = _sessions.value[sessionId]?.diffSummary

    /** True when [sessionId] is in a CPU-idle phase (`waiting_ci` or terminal). */
    fun isCpuIdle(sessionId: String): Boolean =
        _sessions.value[sessionId]?.let { EdgeProgressNotification.isCpuIdlePhase(it.phase) } ?: true
}
