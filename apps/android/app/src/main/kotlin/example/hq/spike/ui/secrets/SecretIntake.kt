package example.hq.spike.ui.secrets

import android.view.View
import android.view.Window
import android.view.WindowManager
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.PendingSecret
import example.hq.spike.data.SECRET_CANCELLED
import example.hq.spike.data.SECRET_DELIVERED
import example.hq.spike.data.SecretResolution
import java.util.WeakHashMap

/** What a card shows once its request is answered: the resolution, and the chat it was asked in (null when it was not tied to one). */
data class SecretReceipt(val resolution: SecretResolution, val threadId: String?)

object SecretWords {
    /** The permanent line a card leaves: names and a target, never a value. */
    fun receipt(res: SecretResolution): String = when (res.status) {
        SECRET_DELIVERED -> "Delivered ${res.varsDelivered.joinToString(", ")} -> ${res.targetSummary} (not saved in chat)"
        SECRET_CANCELLED -> "Cancelled secret request for ${res.targetSummary}"
        else -> "Expired secret request for ${res.targetSummary}"
    }

    /** The Lockbox line says by itself what the key is for and the only places it may go. */
    fun target(req: PendingSecret): String =
        if (req.targetKind == LOCKBOX) req.envFile else "${req.host} -> ${req.cwd}/${req.envFile}"

    const val LOCKBOX = "lockbox"
}

/** The requests a chat shows: its own, and those tied to no chat. A request of another chat waits in the Inbox. */
fun secretsOfChat(all: List<PendingSecret>, threadId: String?): List<PendingSecret> =
    if (threadId == null) emptyList() else all.filter { it.threadId == null || it.threadId == threadId }

fun receiptsOfChat(all: List<SecretReceipt>, threadId: String?): List<SecretReceipt> =
    if (threadId == null) emptyList() else all.filter { it.threadId == null || it.threadId == threadId }

/**
 * What one card holds while the owner types: the values, which are shown, and whether a send is on the way. The values live in
 * this object only (never in saved state, never in a log) and are dropped the moment the request is answered or refused for good.
 */
class SecretCardModel(val request: PendingSecret, private val deliverFailed: String = DELIVER_FAILED, private val cancelFailed: String = CANCEL_FAILED) {
    var values by mutableStateOf<Map<String, String>>(emptyMap())
        private set
    var revealed by mutableStateOf<Set<String>>(emptySet())
        private set
    var busy by mutableStateOf(false)
        private set
    var error by mutableStateOf<String?>(null)
        private set

    /** The lines that hold the keyboard focus right now. */
    private var focused by mutableStateOf<Set<String>>(emptySet())

    fun focus(name: String, on: Boolean) { focused = if (on) focused + name else focused - name }

    /** True while there is something to keep off screenshots: a line is being typed in, or a value is waiting in one. A card with nothing typed is not secret. */
    val needsSecureWindow: Boolean
        get() = focused.isNotEmpty() || values.values.any { it.isNotEmpty() }

    fun type(name: String, value: String) { values = values + (name to value) }

    fun toggle(name: String) { revealed = if (name in revealed) revealed - name else revealed + name }

    val canSubmit: Boolean
        get() = !busy && values.values.any { it.isNotEmpty() } &&
            request.vars.none { !it.optional && values[it.name].orEmpty().isBlank() }

    private fun clear() {
        values = emptyMap()
        revealed = emptySet()
    }

    /** Sends the non-empty values. A delivery clears them at once; a failure the owner can retry keeps them, a gone request drops them. */
    suspend fun submit(fulfill: suspend (String, Map<String, String>) -> SecretResolution): SecretResolution? {
        if (!canSubmit) return null
        busy = true
        error = null
        return try {
            val sent = request.vars.mapNotNull { v -> values[v.name]?.takeIf { it.isNotEmpty() }?.let { v.name to it } }.toMap()
            fulfill(request.requestId, sent).also { clear() }
        } catch (e: HqUnavailable) {
            if (e.status == GONE || e.status == NOT_FOUND) clear()
            error = e.serverMessage ?: deliverFailed
            null
        } finally {
            busy = false
        }
    }

    suspend fun cancel(cancel: suspend (String) -> SecretResolution): SecretResolution? {
        if (busy) return null
        busy = true
        error = null
        return try {
            cancel(request.requestId).also { clear() }
        } catch (e: HqUnavailable) {
            error = e.serverMessage ?: cancelFailed
            null
        } finally {
            busy = false
        }
    }

    private companion object {
        const val GONE = 410
        const val NOT_FOUND = 404
    }
}

private const val DELIVER_FAILED = "Failed to deliver secrets"
private const val CANCEL_FAILED = "Failed to cancel secret request"

/**
 * Keeps a window out of screenshots, screen recordings and the recents thumbnail, and out of autofill, while a secret is being typed.
 * Cards count their holds, so two on screen never clear each other's flag, and a flag somebody else set (the pairing screen) is left alone.
 * Main thread only: composition effects are the only callers.
 */
object SecretEntryWindow {
    private class Hold(var count: Int, val hadFlag: Boolean, val autofill: Int)

    private val holds = WeakHashMap<Window, Hold>()

    fun hold(window: Window) {
        val h = holds[window]
        if (h != null) { h.count++; return }
        val decor = window.decorView
        holds[window] = Hold(1, hadFlag = window.attributes.flags and WindowManager.LayoutParams.FLAG_SECURE != 0, autofill = decor.importantForAutofill)
        window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        decor.importantForAutofill = View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS
    }

    fun release(window: Window) {
        val h = holds[window] ?: return
        if (--h.count > 0) return
        holds.remove(window)
        if (!h.hadFlag) window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
        window.decorView.importantForAutofill = h.autofill
    }

    fun held(window: Window): Boolean = holds[window] != null
}
