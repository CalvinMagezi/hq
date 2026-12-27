package example.hq.spike.ui.skippermissions

import android.app.Application
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import example.hq.spike.data.AFTER_RETURN_MS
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

/** What the shield and its sheet show. [status] is null until HQ has answered once: an older HQ without the switch shows no shield. */
data class SkipPermissionsUi(
    val status: SkipPermissionsStatus? = null,
    val sheetOpen: Boolean = false,
    val busy: Boolean = false,
    /** The last call did not reach HQ; nothing changed. */
    val failed: Boolean = false,
)

enum class SkipPermissionsFor { UntilOff, OneHour, ThreeHours, UntilMorning }

/** Skip permissions: read every 30 seconds while the app is on screen, turned on and off from the Chat head. */
class SkipPermissionsViewModel(app: Application) : AndroidViewModel(app) {
    private val client = HqServices.get(app).client
    private val _ui = MutableStateFlow(SkipPermissionsUi())
    val ui: StateFlow<SkipPermissionsUi> = _ui

    init {
        viewModelScope.launch { pollWhileShown(POLL_MS, onReturnAfterMs = AFTER_RETURN_MS) { read() } }
    }

    /** Counts the taps that change it, so a read that was out during one does not put the old state back. */
    private var changes = 0

    private suspend fun read() {
        val before = changes
        try {
            val status = SkipPermissionsLogic.parse(client.json(PATH))
            if (before == changes) _ui.update { it.copy(status = status) }
        } catch (_: HqUnavailable) {
            // A dropped connection does not turn it off, but its own timer does.
            _ui.update { ui -> ui.copy(status = ui.status?.let { SkipPermissionsLogic.unheard(it, Instant.now().epochSecond) }) }
        }
    }

    fun open() = _ui.update { it.copy(sheetOpen = true, failed = false) }
    fun close() = _ui.update { it.copy(sheetOpen = false, failed = false) }

    fun turnOn(how: SkipPermissionsFor) {
        val minutes = when (how) {
            SkipPermissionsFor.UntilOff -> null
            SkipPermissionsFor.OneHour -> SkipPermissionsLogic.ONE_HOUR
            SkipPermissionsFor.ThreeHours -> SkipPermissionsLogic.THREE_HOURS
            SkipPermissionsFor.UntilMorning -> SkipPermissionsLogic.minutesUntil(SkipPermissionsLogic.MORNING_HOUR, Instant.now(), ZoneId.systemDefault())
        }
        call(PATH, JSONObject().apply { minutes?.let { put("minutes", it) } })
    }

    fun turnOff() = call("$PATH/off", JSONObject())

    private fun call(path: String, body: JSONObject) {
        if (_ui.value.busy) return
        changes++
        _ui.update { it.copy(busy = true, failed = false) }
        viewModelScope.launch {
            try {
                val status = SkipPermissionsLogic.parse(client.postJson(path, body))
                changes++
                _ui.update { it.copy(status = status, busy = false, sheetOpen = false) }
            } catch (_: HqUnavailable) {
                _ui.update { it.copy(busy = false, failed = true) }
            }
        }
    }

    private companion object {
        const val PATH = "/api/skip-permissions"
        const val POLL_MS = 30_000L
    }
}
