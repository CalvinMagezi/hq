package example.hq.spike.bridge

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.BatteryManager
import android.util.Log
import java.io.File

/**
 * Writes this phone's battery and charger to `hqhome/device-power.json` whenever they change, so the bridge can tell the phone it
 * shares HQ with how this one is (`hub-state`, `docs/plans/hub-follow-and-failover.md`). Only the percent, whether it is on a
 * charger and the time are written: nothing else about the phone leaves it. A reading the bridge finds older than 15 minutes counts
 * as unknown there, so a phone that stops writing does not look healthy.
 */
class PowerWatcher(private val context: Context) {
    private var registered = false

    private val receiver = object : BroadcastReceiver() {
        override fun onReceive(c: Context, intent: Intent) { write(intent) }
    }

    /** Writes the reading now (the battery broadcast is sticky) and again on every change. */
    fun start() {
        if (registered) return
        val sticky = runCatching { context.registerReceiver(receiver, IntentFilter(Intent.ACTION_BATTERY_CHANGED)) }.getOrNull()
        registered = true
        sticky?.let(::write)
    }

    fun stop() {
        if (!registered) return
        registered = false
        runCatching { context.unregisterReceiver(receiver) }
    }

    private fun write(intent: Intent) {
        val level = intent.getIntExtra(BatteryManager.EXTRA_LEVEL, -1)
        val scale = intent.getIntExtra(BatteryManager.EXTRA_SCALE, -1)
        val status = intent.getIntExtra(BatteryManager.EXTRA_STATUS, -1)
        val plugged = intent.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0)
        val body = report(percent(level, scale), charging(status, plugged), System.currentTimeMillis())
        val file = File(File(context.filesDir, "hqhome").apply { mkdirs() }, FILE)
        // Written beside it and moved in, so the bridge never reads half a line.
        runCatching {
            val part = File(file.path + ".part")
            part.writeText(body)
            if (!part.renameTo(file)) part.delete()
        }.onFailure { Log.w(TAG, "could not write the power reading: ${it.javaClass.simpleName}") }
    }

    companion object {
        const val FILE = "device-power.json"
        private const val TAG = "PowerWatcher"

        /** 0 to 100, or null when the system gave no level. */
        internal fun percent(level: Int, scale: Int): Int? =
            if (level < 0 || scale <= 0) null else (level * 100 / scale).coerceIn(0, 100)

        /** On a charger or not, or null when the system did not say. A full battery still on a charger counts as charging. */
        internal fun charging(status: Int, plugged: Int): Boolean? = when {
            plugged != 0 -> true
            status == BatteryManager.BATTERY_STATUS_UNKNOWN || status < 0 -> null
            else -> false
        }

        /** The file's text; a missing reading is written as null so the other phone sees "unknown", never a guess. */
        internal fun report(percent: Int?, charging: Boolean?, atMs: Long): String =
            """{"battery_percent":${percent ?: "null"},"on_charger":${charging ?: "null"},"at":$atMs}"""
    }
}
