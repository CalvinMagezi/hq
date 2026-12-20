package example.hq.spike.ui.chat

import android.app.Application
import example.hq.spike.R
import example.hq.spike.data.HqClient
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.laneQuotas
import example.hq.spike.data.pollWhileShown
import example.hq.spike.data.stopTeam
import example.hq.spike.data.teams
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
        readTeams(threadId)
    }

    /** The teams are read with the helpers, so a stop or a new helper shows at once. A failed read keeps what is shown. */
    private suspend fun readTeams(threadId: String) {
        val fresh = try { client.teams() } catch (e: HqUnavailable) { return }
        state.update { if (it.threadId != threadId) it else it.copy(sessions = SessionsReducer.teamsLoaded(it.sessions, fresh)) }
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

    /** Opens one team's sheet, and keeps its members fresh while it shows. */
    fun openTeam(id: String) {
        val thread = state.value.threadId ?: return
        state.update { it.copy(sessions = SessionsReducer.teamOpened(it.sessions, id)) }
        poll?.cancel()
        poll = scope.launch { pollWhileShown(SESSIONS_POLL_MS) { refresh(thread) } }
    }

    fun closeTeam() {
        poll?.cancel()
        state.update { it.copy(sessions = SessionsReducer.teamClosed(it.sessions)) }
    }

    /** Ends the team's running helpers. The sheet asks first; this only does it and says what happened. */
    fun stopTeam(id: String) {
        if (id in state.value.sessions.stoppingTeams) return
        state.update { it.copy(sessions = SessionsReducer.teamStopRequested(it.sessions, id)) }
        scope.launch {
            try {
                val done = client.stopTeam(id)
                state.update { it.copy(sessions = SessionsReducer.teamStopDone(it.sessions, id), notice = Notice(if (done.failed > 0) app.getString(R.string.teams_stop_partial, done.failed) else app.getString(R.string.teams_stop_done))) }
                state.value.threadId?.let { refresh(it) }
            } catch (e: HqUnavailable) {
                state.update { it.copy(sessions = SessionsReducer.teamStopDone(it.sessions, id), notice = Notice(app.getString(R.string.teams_stop_failed, (e.serverMessage ?: e.message).orEmpty().take(60)))) }
            }
        }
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
