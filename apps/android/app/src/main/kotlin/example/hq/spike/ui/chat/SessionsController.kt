package example.hq.spike.ui.chat

import android.app.Application
import example.hq.spike.R
import example.hq.spike.data.HqClient
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.setSessionDrive
import example.hq.spike.data.pollWhileShown
import example.hq.spike.data.unwatchSession
import example.hq.spike.data.watchedSessions
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/** The helpers (watched sessions) of the open chat: reading them, the sheet's polling, Drive on or off, and stopping a watch. */
class SessionsController(
    private val app: Application,
    private val client: HqClient,
    private val state: MutableStateFlow<ChatUiState>,
    private val scope: CoroutineScope,
) {
    private var poll: Job? = null

    /** Stops the sheet's polling; a chat opening or closing calls this. */
    fun cancelPoll() {
        poll?.cancel()
    }

    suspend fun refresh(threadId: String) {
        val fresh = try { client.watchedSessions(threadId) } catch (e: HqUnavailable) {
            // Keep what is shown; only a person looking at the sheet needs to hear it failed.
            if (state.value.sessions.open && threadId == state.value.threadId) tell(R.string.sessions_load_failed)
            return
        }
        state.update { if (it.threadId != threadId) it else it.copy(sessions = SessionsReducer.loaded(it.sessions, fresh)) }
    }

    fun refreshOnce() {
        val id = state.value.threadId ?: return
        scope.launch { refresh(id) }
    }

    private fun tell(text: Int) = state.update { it.copy(notice = Notice(app.getString(text))) }

    /** While the sheet is open the list is read again every few seconds, so a status change shows without a sync event. */
    fun open() {
        val id = state.value.threadId ?: return
        state.update { it.copy(sessions = it.sessions.copy(open = true)) }
        poll?.cancel()
        // Only while the app is in front: a sheet left open must not keep asking HQ with the screen off.
        poll = scope.launch { pollWhileShown(SESSIONS_POLL_MS) { refresh(id) } }
    }

    fun close() {
        poll?.cancel()
        state.update { it.copy(sessions = it.sessions.copy(open = false)) }
    }

    fun setDrive(id: String, drive: Boolean) {
        val before = state.value.sessions
        val was = before.sessions.firstOrNull { it.id == id }?.drive ?: return
        if (id in before.busy) return
        state.update { it.copy(sessions = SessionsReducer.driveRequested(it.sessions, id, drive)) }
        scope.launch {
            try {
                val saved = client.setSessionDrive(id, drive)
                state.update { it.copy(sessions = SessionsReducer.driveSaved(it.sessions, saved)) }
            } catch (e: HqUnavailable) {
                state.update { it.copy(sessions = SessionsReducer.driveFailed(it.sessions, id, was)) }
                tell(if (e.status == HTTP_CONFLICT) R.string.sessions_drive_refused else R.string.sessions_drive_failed)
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
        const val HTTP_CONFLICT = 409
        const val SESSIONS_POLL_MS = 5_000L
    }
}
