package example.hq.spike.ui.chat

import android.app.Application
import example.hq.spike.R
import example.hq.spike.data.HqClient
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.laneQuotas
import example.hq.spike.data.pollWhileShown
import example.hq.spike.data.unwatchSession
import example.hq.spike.data.watchedSessions
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/** The helpers (watched sessions) of the open chat: reading them and their allowances, the details' polling, and stopping a watch. HQ drives every helper it starts, so there is nothing to switch. */
class SessionsController(
    private val app: Application,
    private val client: HqClient,
    private val state: MutableStateFlow<ChatUiState>,
    private val scope: CoroutineScope,
) {
    private var poll: Job? = null
    private var lanesAt = 0L

    /** Stops the sheet's polling; a chat opening or closing calls this. */
    fun cancelPoll() {
        poll?.cancel()
    }

    suspend fun refresh(threadId: String) {
        val fresh = try { client.watchedSessions(threadId) } catch (e: HqUnavailable) {
            // Keep what is shown; only a person looking at the sheet needs to hear it failed.
            if (state.value.sessions.openId != null && threadId == state.value.threadId) tell(R.string.sessions_load_failed)
            return
        }
        state.update { if (it.threadId != threadId) it else it.copy(sessions = SessionsReducer.loaded(it.sessions, fresh)) }
        readLanes(threadId)
    }

    /** The allowance behind each helper's ring: asked about once a minute, and only while a helper runs. A failed read keeps what is shown. */
    private suspend fun readLanes(threadId: String) {
        val now = System.currentTimeMillis()
        if (state.value.sessions.count == 0 || now - lanesAt < LANES_MS) return
        lanesAt = now
        val report = try { client.laneQuotas() } catch (e: HqUnavailable) { return }
        state.update { if (it.threadId != threadId) it else it.copy(sessions = it.sessions.copy(lanes = report)) }
    }

    fun refreshOnce() {
        val id = state.value.threadId ?: return
        scope.launch { refresh(id) }
    }

    private fun tell(text: Int) = state.update { it.copy(notice = Notice(app.getString(text))) }

    /** While a helper's details are open the list is read again every few seconds, so a status change shows without a sync event. */
    fun open(id: String) {
        val thread = state.value.threadId ?: return
        state.update { it.copy(sessions = it.sessions.copy(openId = id)) }
        poll?.cancel()
        // Only while the app is in front: details left open must not keep asking HQ with the screen off.
        poll = scope.launch { pollWhileShown(SESSIONS_POLL_MS) { refresh(thread) } }
    }

    fun close() {
        poll?.cancel()
        state.update { it.copy(sessions = it.sessions.copy(openId = null)) }
    }

    fun stopWatching(id: String) {
        if (id in state.value.sessions.busy) return
        state.update { it.copy(sessions = SessionsReducer.stopRequested(it.sessions, id)) }
        scope.launch {
            try {
                client.unwatchSession(id)
                state.update { it.copy(sessions = SessionsReducer.stopped(it.sessions, id)) }
            } catch (e: HqUnavailable) {
                state.update { it.copy(sessions = SessionsReducer.stopFailed(it.sessions, id)) }
                tell(R.string.sessions_unwatch_failed)
            }
        }
    }

    private companion object {
        const val LANES_MS = 60_000L
        const val SESSIONS_POLL_MS = 5_000L
    }
}
