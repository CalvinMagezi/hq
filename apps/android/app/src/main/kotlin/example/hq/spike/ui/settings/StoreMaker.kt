package example.hq.spike.ui.settings

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch

/**
 * Makes a cold storage store and holds its recovery code until the owner says it is written down. HQ gives the code once and does
 * not keep it, so it must outlive the page: turning the phone, or leaving Backup while the store is being made, used to lose it
 * for good. It stays in memory only, never in saved state or on disk.
 */
internal class StoreMaker(private val scope: CoroutineScope) {
    sealed interface State {
        data object Idle : State
        data object Making : State
        data class Made(val name: String, val code: String) : State
        data object Failed : State
    }

    private val _state = MutableStateFlow<State>(State.Idle)
    val state: StateFlow<State> = _state

    /** Does nothing while a store is being made or while a code still waits to be written down. */
    fun make(name: String, call: suspend () -> String) {
        if (_state.value is State.Making || _state.value is State.Made) return
        _state.value = State.Making
        scope.launch {
            _state.value = try {
                State.Made(name, call())
            } catch (e: CancellationException) {
                _state.value = State.Idle
                throw e
            } catch (_: Exception) {
                State.Failed
            }
        }
    }

    /** The owner has written the code down: it is gone from here too. */
    fun writtenDown() { if (_state.value is State.Made) _state.value = State.Idle }

    /** The failure has been read, or the form is open again. A code that waits is never cleared this way. */
    fun clearFailure() { if (_state.value is State.Failed) _state.value = State.Idle }

    companion object {
        val shared = StoreMaker(CoroutineScope(SupervisorJob() + Dispatchers.IO))
    }
}
