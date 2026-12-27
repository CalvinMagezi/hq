package example.hq.spike.ui.screenwatch

import android.app.Application
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.net.Uri
import android.util.Base64
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import example.hq.spike.data.AFTER_RETURN_MS
import example.hq.spike.update.AppVisibility
import example.hq.spike.data.HqServices
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.pollWhileShown
import example.hq.spike.data.readWhenMoved
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject

data class ScreenWatchUi(
    val seen: Watched? = null,
    /** The owner hid the picture: nothing of it is asked for. */
    val open: Boolean = true,
    val picture: Bitmap? = null,
    /** The last Stop did not reach HQ. */
    val stopFailed: Boolean = false,
)

/** What HQ is doing on a screen, read when HQ says it changed, and the live picture while it is shown. */
class ScreenWatchViewModel(app: Application) : AndroidViewModel(app) {
    private val services = HqServices.get(app)
    private val client = services.client
    private val _ui = MutableStateFlow(ScreenWatchUi())
    val ui: StateFlow<ScreenWatchUi> = _ui

    /** What a new picture depends on: not the words of the step. */
    private data class Screen(val seen: Watched?, val open: Boolean) {
        override fun equals(other: Any?) = other is Screen && other.open == open && key(other.seen) == key(seen)
        override fun hashCode() = key(seen).hashCode() * 31 + open.hashCode()
        private fun key(w: Watched?) = w?.let { Triple(it.id, it.display, it.host) }
    }

    init {
        viewModelScope.launch { readWhenMoved(services.screenMoved) { read() } }
        // The backstop for a change said while the socket was down.
        viewModelScope.launch { pollWhileShown(POLL_MS, onReturnAfterMs = AFTER_RETURN_MS) { read() } }
        // Nothing says HQ has finished: the answer says how long it counts for.
        viewModelScope.launch {
            _ui.map { it.seen }.distinctUntilChanged().collectLatest { seen ->
                if (seen == null) return@collectLatest
                delay(seen.quietMs + 500)
                read()
            }
        }
        viewModelScope.launch {
            combine(_ui.map { Screen(it.seen, it.open) }.distinctUntilChanged(), AppVisibility.onScreen) { screen, shown -> screen to shown }
                .collectLatest { (screen, shown) ->
                    val seen = screen.seen
                    if (shown && screen.open && seen != null && seen.host != ScreenWatchLogic.THIS_PHONE) watch(seen)
                }
        }
    }

    private suspend fun read() {
        try {
            val seen = ScreenWatchLogic.parse(client.json(PATH))
            _ui.update { ui ->
                // A different screen starts with no picture, never with the last one's.
                val same = seen != null && ui.seen?.id == seen.id && ui.seen.display == seen.display
                ui.copy(seen = seen, picture = ui.picture.takeIf { same }, stopFailed = ui.stopFailed && same)
            }
        } catch (_: HqUnavailable) {
            // An HQ that serves no screens, or one that cannot be reached: what was shown runs out by itself.
        }
    }

    private suspend fun watch(seen: Watched) {
        var since: String? = null
        var held: Bitmap? = _ui.value.picture
        while (true) {
            try {
                val got = client.postJson("${at(seen.host)}/look", ScreenWatchLogic.look(seen, since))
                val unchanged = got.optBoolean("unchanged")
                var bytes = 0
                if (!unchanged) {
                    val painted = withContext(Dispatchers.Default) { paint(held, got) }
                    bytes = painted.second
                    held = painted.first
                    // Parts that did not fit what is there: ask for the whole picture.
                    since = if (painted.first == null) null else got.optString("etag")
                    painted.first?.let { picture -> _ui.update { it.copy(picture = picture) } }
                }
                delay(ScreenWatchLogic.gapMs(got.optBoolean("live"), unchanged, bytes))
            } catch (_: HqUnavailable) {
                delay(RETRY_MS)
            }
        }
    }

    /** The picture with the answer on it (null when its parts have nothing to go on), and how many bytes of it travelled. */
    private fun paint(held: Bitmap?, got: JSONObject): Pair<Bitmap?, Int> {
        var bytes = 0
        fun decode(b64: String): Bitmap? {
            bytes += b64.length
            val raw = try { Base64.decode(b64, Base64.DEFAULT) } catch (_: IllegalArgumentException) { return null }
            return BitmapFactory.decodeByteArray(raw, 0, raw.size)
        }
        val whole = got.optString("jpeg_b64")
        if (whole.isNotEmpty()) return decode(whole) to bytes
        val fits = held != null && held.width == got.optInt("width") && held.height == got.optInt("height")
        val parts = got.optJSONArray("patches")
        if (!fits || parts == null) return null to bytes
        val next = held!!.copy(Bitmap.Config.ARGB_8888, true)
        val canvas = Canvas(next)
        for (i in 0 until parts.length()) {
            val part = parts.optJSONObject(i) ?: continue
            val image = decode(part.optString("jpeg_b64")) ?: return null to bytes
            canvas.drawBitmap(image, part.optInt("x").toFloat(), part.optInt("y").toFloat(), null)
        }
        return next to bytes
    }

    fun toggle() = _ui.update { it.copy(open = !it.open) }

    /** Takes the screen back from HQ. [then] runs once it is stopped, with what to open the Screen page on. */
    fun stop(then: ((String) -> Unit)? = null) {
        val seen = _ui.value.seen ?: return
        viewModelScope.launch {
            try {
                client.postJson("${at(seen.host)}/stop", JSONObject())
                _ui.update { it.copy(stopFailed = false) }
                then?.invoke(seen.id)
                read()
            } catch (_: HqUnavailable) {
                _ui.update { it.copy(stopFailed = true) }
            }
        }
    }

    private fun at(host: String) = "/api/screen/${Uri.encode(host)}"

    private companion object {
        const val PATH = "/api/screen/activity"
        const val POLL_MS = 30_000L
        const val RETRY_MS = 4_000L
    }
}
