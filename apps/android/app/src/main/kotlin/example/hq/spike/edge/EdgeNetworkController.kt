package example.hq.spike.edge

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch

/**
 * Watches Android network connectivity via [ConnectivityManager.NetworkCallback] and notifies the
 * local Rust daemon (`POST /api/edge/network`) on connectivity loss and recovery.
 *
 * Deduplicates consecutive identical states so signal-strength fluctuations never trigger retry
 * storms or redundant daemon calls.
 */
class EdgeNetworkController(
    private val scope: CoroutineScope,
    private val notifyDaemon: suspend (Boolean) -> Unit,
) {
    private val _online = MutableStateFlow(true)
    val online: StateFlow<Boolean> = _online

    @Volatile
    private var lastSent: Boolean? = null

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
        onNetworkStateChanged(initiallyOnline)
        try {
            cm.registerDefaultNetworkCallback(callback)
            registered = true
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
        if (lastSent == isOnline) return
        lastSent = isOnline
        scope.launch {
            runCatching { notifyDaemon(isOnline) }
        }
    }

    private fun isValidated(caps: NetworkCapabilities?): Boolean =
        caps != null && caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED)
}
