package example.hq.spike.hotspot

import android.content.Context
import example.hq.spike.Bell
import example.hq.spike.bridge.HubAsk
import org.json.JSONObject
import java.io.File
import java.util.function.BooleanSupplier

/**
 * HQ asking this phone for its hotspot from away (docs/POWER_CUTS.md). The bridge writes `hotspot.want` when a paired
 * device the owner let asks, and this writes `hotspot.json`, which the bridge hands back and deletes. It works whether or
 * not the automatic switch is on.
 */
object HotspotAsk {
    const val WANT = "hotspot.want"
    const val FILE = "hotspot.json"
    const val ON = "on"
    const val OFF = "off"
    const val STATUS = "status"

    private val bell = Bell()

    /** What the phone says back. [why] is null when the ask was done. */
    internal data class Answer(
        val why: String?,
        val hotspot: Boolean,
        val automatic: Boolean,
        val battery: Int?,
        val charging: Boolean,
        /** Null when the phone is not watching Wi-Fi, so it cannot say. */
        val wifi: HotspotRules.Wifi?,
        val usedBytes: Long?,
    )

    /** One of the three words this answers to, or null for anything else. */
    internal fun verbOf(text: String): String? = text.trim().takeIf { it == ON || it == OFF || it == STATUS }

    internal fun body(verb: String, atSeconds: Long, a: Answer): String = JSONObject().apply {
        put("verb", verb)
        put("at", atSeconds)
        a.why?.let { put("why", it) }
        put("hotspot", a.hotspot)
        put("automatic", a.automatic)
        a.battery?.let { put("battery", it) }
        put("charging", a.charging)
        a.wifi?.let { put("wifi", it.name.lowercase()) }
        a.usedBytes?.let { put("used_mb", it / (1024 * 1024)) }
    }.toString()

    /** The service is ending: the loop looks at once and ends. */
    @JvmStatic fun wake() = bell.ring()

    @JvmStatic
    fun watch(context: Context, alive: BooleanSupplier) {
        val dir = File(context.filesDir, "hqhome").apply { mkdirs() }
        val want = File(dir, WANT)
        val file = File(dir, FILE)
        var seen = want.lastModified()
        val asks = HubAsk(dir, WANT, bell).apply { startWatching() }
        try {
            while (alive.getAsBoolean()) {
                val stamp = want.lastModified()
                if (stamp != seen) {
                    seen = stamp
                    val verb = runCatching { verbOf(want.readText()) }.getOrNull()
                    if (verb != null) PowerCutHotspot.ask(context, verb) { write(file, body(verb, System.currentTimeMillis() / 1000, it)) }
                }
                bell.await(HubAsk.LOOK_MS)
            }
        } catch (_: InterruptedException) {
            // The service ended.
        } finally {
            asks.stopWatching()
        }
    }

    private fun write(file: File, body: String) {
        runCatching {
            val part = File(file.path + ".part")
            part.writeText(body)
            if (!part.renameTo(file)) part.delete()
        }
    }
}
