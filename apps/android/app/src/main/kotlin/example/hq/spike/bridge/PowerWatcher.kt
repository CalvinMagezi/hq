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
        val pct = percent(level, scale)
        val charging = charging(status, plugged)
        val body = report(pct, charging, System.currentTimeMillis(), goodbye = flat(pct, charging))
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

        /** At or below this percent and not charging, the phone is about to go dark and says so (`LAST_WORDS_PERCENT` in `hq_lease::failover`). */
        internal const val LAST_WORDS_PERCENT = 5

        /** True only for a known low level on a phone known not to be charging; a missing reading never says goodbye. */
        internal fun flat(percent: Int?, charging: Boolean?) = percent != null && charging == false && percent <= LAST_WORDS_PERCENT

        /** The file's text; a missing reading is written as null so the other phone sees "unknown", never a guess. A goodbye is added only when true. */
        internal fun report(percent: Int?, charging: Boolean?, atMs: Long, goodbye: Boolean = false): String {
            val bye = if (goodbye) "\"goodbye\":true," else ""
            return """{"battery_percent":${percent ?: "null"},"on_charger":${charging ?: "null"},$bye"at":$atMs}"""
        }
    }
}
