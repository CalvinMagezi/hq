package example.hq.spike.edge

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.launch

/**
 * Watches Android network connectivity via [ConnectivityManager.NetworkCallback] and notifies the
 * local Rust daemon (`POST /api/edge/network`) on connectivity loss and recovery.
 *
 * Deduplicates consecutive identical states so signal-strength fluctuations never trigger retry
 * storms or redundant daemon calls.
 */
class EdgeNetworkController(
    scope: CoroutineScope,
    private val firstRetryMs: Long = FIRST_RETRY_MS,
    private val notifyDaemon: suspend (Boolean) -> Unit,
) {
    private val _online = MutableStateFlow(true)
    val online: StateFlow<Boolean> = _online

    /** The state the daemon should hear. A new one replaces a failing older one, and a repeat is dropped. */
    private val desired = MutableStateFlow<Boolean?>(null)

    init {
        scope.launch { desired.filterNotNull().collectLatest { deliver(it) } }
    }

    private suspend fun deliver(online: Boolean) {
        var wait = firstRetryMs
        // A lost "online" would leave edge sessions paused for good, so it is resent until HQ takes it.
        while (!delivered(online)) {
            delay(wait)
            wait = minOf(wait * 2, MAX_RETRY_MS)
        }
    }

    private suspend fun delivered(online: Boolean): Boolean =
        try {
            notifyDaemon(online)
            true
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            false
        }

    @Volatile
    private var registered = false

    private var manager: ConnectivityManager? = null

    private val callback = object : ConnectivityManager.NetworkCallback() {
        override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) {
            onNetworkStateChanged(isValidated(caps))
        }

        override fun onLost(network: Network) {
            onNetworkStateChanged(false)
        }
    }

    /** Registers the platform [ConnectivityManager.NetworkCallback]. Safe to call once. */
    fun start(context: Context) {
        if (registered) return
        val cm = context.getSystemService(ConnectivityManager::class.java) ?: return
        manager = cm
        val initiallyOnline = isValidated(cm.getNetworkCapabilities(cm.activeNetwork))
        try {
            cm.registerDefaultNetworkCallback(callback)
            registered = true
            // Only after registration succeeds: without a callback nothing would ever report recovery.
            onNetworkStateChanged(initiallyOnline)
        } catch (_: SecurityException) {
            // Some OEM builds restrict network callbacks without extra state; stay online-assumed.
        } catch (_: RuntimeException) {
            // Avoid crashing if the system callback table is full.
        }
    }

    fun stop() {
        if (!registered) return
        registered = false
        runCatching { manager?.unregisterNetworkCallback(callback) }
    }

    /**
     * Handles a connectivity transition. Only notifies the daemon when the online state actually
     * changes, preventing retry storms and wakeups on no-op capability updates.
     */
    fun onNetworkStateChanged(isOnline: Boolean) {
        _online.value = isOnline
        desired.value = isOnline
    }

    private fun isValidated(caps: NetworkCapabilities?): Boolean =
        caps != null && caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED)

    private companion object {
        const val FIRST_RETRY_MS = 1_000L
        const val MAX_RETRY_MS = 30_000L
    }
}
