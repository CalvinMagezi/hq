package example.hq.spike.measure

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.TrafficStats
import android.os.Build
import android.os.Process
import android.os.SystemClock

/**
 * Feeds "Everything else" from Android's own count of this app's bytes ([Counters.addTraffic]). The hq child, Caddy and the
 * WebView run as this app, so a chat turn's request to the AI service (about 42 KB up before the conversation itself) lands
 * here. Android does not say which network a byte took, so HQ looks whenever the network changes, putting what came before on
 * the network that is ending, and every few minutes between.
 *
 * Android 9 and newer only: before it the per-app count can take in traffic between the app's own parts on the phone (the
 * WebView talking to hq), which costs nothing and would make the line read far too high.
 */
object TrafficWatch {
    private const val LOOK_EVERY_MS = 5 * 60_000L

    @Volatile private var lastMetered: Boolean? = null

    fun supported(): Boolean = Build.VERSION.SDK_INT >= Build.VERSION_CODES.P

    /** One look now: what grew since the last one goes on the network the phone was on. */
    @Synchronized
    fun look(context: Context, counters: Counters = Counters.get(context)) {
        if (!supported()) return
        val uid = Process.myUid()
        val tx = TrafficStats.getUidTxBytes(uid)
        val rx = TrafficStats.getUidRxBytes(uid)
        if (tx == TrafficStats.UNSUPPORTED.toLong() || rx == TrafficStats.UNSUPPORTED.toLong()) return
        val nowMetered = Counters.metered(context)
        val metered = lastMetered ?: nowMetered
        lastMetered = nowMetered
        counters.addTraffic(tx + rx, System.currentTimeMillis() - SystemClock.elapsedRealtime(), metered)
    }

    /** Runs in the hub service's own thread while [alive]: a look at each change of network, and every few minutes. */
    @JvmStatic
    fun watch(context: Context, alive: () -> Boolean) {
        if (!supported()) return
        val app = context.applicationContext
        val cm = app.getSystemService(ConnectivityManager::class.java) ?: return
        val callback = object : ConnectivityManager.NetworkCallback() {
            private var seen: Pair<Network, Boolean>? = null

            // Signal strength alone changes the capabilities every few seconds on some phones; only a new network or a change
            // of metered is worth a look.
            override fun onCapabilitiesChanged(network: Network, networkCapabilities: NetworkCapabilities) {
                val now = network to !networkCapabilities.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)
                if (now != seen) { seen = now; look(app) }
            }

            override fun onLost(network: Network) { seen = null; look(app) }
        }
        try {
            cm.registerDefaultNetworkCallback(callback)
        } catch (_: RuntimeException) {
            // Too many callbacks for this app: the timed looks still count, only less sure of the network.
        }
        try {
            while (alive()) {
                look(app)
                Thread.sleep(LOOK_EVERY_MS)
            }
        } catch (_: InterruptedException) {
            // The service is stopping.
        } finally {
            look(app)
            try { cm.unregisterNetworkCallback(callback) } catch (_: RuntimeException) { }
        }
    }
}
