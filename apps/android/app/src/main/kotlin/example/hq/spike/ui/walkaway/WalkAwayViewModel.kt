package example.hq.spike.ui.walkaway

import android.app.Application
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import example.hq.spike.data.HqServices
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.pollWhileShown
import java.time.Instant
import java.time.ZoneId
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import org.json.JSONObject

/** What the walk-away button, strip and sheet show. */
data class WalkAwayUi(
    val status: WalkAwayStatus = WalkAwayStatus(),
    val sheetOpen: Boolean = false,
    val note: String = "",
    val busy: Boolean = false,
    /** The last call did not reach HQ; nothing changed. */
    val failed: Boolean = false,
)

enum class WalkAwayChoice { OneHour, ThreeHours, UntilMorning }

/** Walk-away mode: read every 30 seconds while the app is on screen, started, extended and stopped from the Chat head. */
class WalkAwayViewModel(app: Application) : AndroidViewModel(app) {
    private val client = HqServices.get(app).client
    private val _ui = MutableStateFlow(WalkAwayUi())
    val ui: StateFlow<WalkAwayUi> = _ui

    init {
        viewModelScope.launch { pollWhileShown(POLL_MS) { read() } }
    }

    /** Counts the taps that change walk-away, so a read that was out during one does not put the old state back. */
    private var changes = 0

    private suspend fun read() {
        val before = changes
        try {
            val status = WalkAwayLogic.parse(client.json("/api/walk-away"))
            if (before == changes) _ui.update { it.copy(status = status) }
        } catch (_: HqUnavailable) {
            // A dropped connection does not end walking away, but its own end time does.
            _ui.update { it.copy(status = WalkAwayLogic.unheard(it.status, Instant.now().epochSecond)) }
        }
    }

    fun open() = _ui.update { it.copy(sheetOpen = true, failed = false) }
    /** The note stays for the next time the sheet opens: a tap outside it is easily an accident. */
    fun close() = _ui.update { it.copy(sheetOpen = false, failed = false) }
    fun note(text: String) = _ui.update { it.copy(note = text) }

    fun start(choice: WalkAwayChoice) {
        val max = _ui.value.status.maxMinutes
        val minutes = WalkAwayLogic.clamp(
            when (choice) {
                WalkAwayChoice.OneHour -> WalkAwayLogic.ONE_HOUR
                WalkAwayChoice.ThreeHours -> WalkAwayLogic.THREE_HOURS
                WalkAwayChoice.UntilMorning -> WalkAwayLogic.minutesUntil(WalkAwayLogic.MORNING_HOUR, Instant.now(), ZoneId.systemDefault())
            },
            max,
        )
        val body = JSONObject().put("minutes", minutes).apply { _ui.value.note.trim().takeIf { it.isNotEmpty() }?.let { put("note", it) } }
        call("/api/walk-away", body, closeSheet = true)
    }

    fun extend() = call("/api/walk-away/extend", JSONObject(), closeSheet = false)
    fun stop() = call("/api/walk-away/stop", JSONObject(), closeSheet = false)

    private fun call(path: String, body: JSONObject, closeSheet: Boolean) {
        if (_ui.value.busy) return
        changes++
        _ui.update { it.copy(busy = true, failed = false) }
        viewModelScope.launch {
            try {
                val status = WalkAwayLogic.parse(client.postJson(path, body))
                changes++
                _ui.update { it.copy(status = status, busy = false, sheetOpen = if (closeSheet) false else it.sheetOpen, note = if (closeSheet) "" else it.note) }
            } catch (_: HqUnavailable) {
                _ui.update { it.copy(busy = false, failed = true) }
            }
        }
    }

    private companion object {
        const val POLL_MS = 30_000L
    }
}
