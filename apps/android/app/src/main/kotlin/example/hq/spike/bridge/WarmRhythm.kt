package example.hq.spike.bridge

import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.net.ConnectivityManager
import android.os.BatteryManager
import android.util.Log

/**
 * While this phone shows another phone's HQ, asks the bridge for a fresh copy of that HQ's newest backup every fifteen minutes, but
 * only on an unmetered network or a charger, so the copy never eats mobile data or the battery (`docs/plans/hub-follow-and-failover.md`,
 * "Warm copy"). One copy is asked for as soon as the HQ is shown. A turn that is skipped for the network or the battery tries again
 * sooner than a turn that ran. On an unmetered network the other phone is also asked to make a newer copy first, since its
 * scheduled backup is only daily.
 */
object WarmRhythm {
    private const val TAG = "WarmRhythm"
    private const val RUN_MS = 15 * 60 * 1000L
    private const val RETRY_MS = 2 * 60 * 1000L

    /** The pull is worth making now: on a charger, or on a network that is not metered. A phone that cannot say counts as not allowed. */
    internal fun allowed(charging: Boolean?, metered: Boolean?): Boolean = charging == true || metered == false

    /** A newer copy is worth asking for only where fetching it costs nothing: a charger alone may still be on mobile data. */
    internal fun wantsFresh(metered: Boolean?): Boolean = metered == false

    /** The wait before the next try. */
    internal fun nextWaitMs(ran: Boolean): Long = if (ran) RUN_MS else RETRY_MS

    @Volatile private var thread: Thread? = null

    @Synchronized
    fun start(context: Context, ask: (fresh: Boolean) -> Boolean) {
        stop()
        val app = context.applicationContext
        val t = Thread({
            while (!Thread.currentThread().isInterrupted) {
                val metered = metered(app)
                val ran = if (allowed(charging(app), metered)) ask(wantsFresh(metered)) else false
                try { Thread.sleep(nextWaitMs(ran)) } catch (_: InterruptedException) { return@Thread }
            }
        }, "warm-rhythm")
        t.isDaemon = true
        thread = t
        t.start()
        Log.i(TAG, "started")
    }

    @Synchronized
    fun stop() {
        thread?.interrupt()
        thread = null
    }

    private fun charging(context: Context): Boolean? {
        val sticky = runCatching { context.registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED)) }.getOrNull() ?: return null
        return PowerWatcher.charging(sticky.getIntExtra(BatteryManager.EXTRA_STATUS, -1), sticky.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0))
    }

    private fun metered(context: Context): Boolean? =
        runCatching { context.getSystemService(ConnectivityManager::class.java).isActiveNetworkMetered }.getOrNull()
}
