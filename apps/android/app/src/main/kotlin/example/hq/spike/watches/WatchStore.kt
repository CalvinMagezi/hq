package example.hq.spike.watches

import android.content.Context
import org.json.JSONArray

/**
 * What this phone keeps about its watches: HQ's last lists, which message watches the owner turned on here, how far into the
 * messages it has looked, and which firings HQ has not heard of yet. It never holds a word of a message or a notification.
 */
internal class WatchStore(context: Context) {
    private val prefs = context.applicationContext.getSharedPreferences(FILE, Context.MODE_PRIVATE)

    fun keepList(server: Boolean, body: String) = prefs.edit().putString(list(server), body).apply()

    fun forgetList(server: Boolean) = prefs.edit().remove(list(server)).apply()

    fun watches(): List<PhoneWatch> = listOf(false, true).flatMap { server ->
        prefs.getString(list(server), null)?.let { WatchRules.parse(it, server) }.orEmpty()
    }

    /** Whether the owner turned this watch on, on this phone, for the rule it has now. */
    fun armed(w: PhoneWatch): Boolean = prefs.getString(ARMED + w.key, null) == w.spec

    /** The owner's tap. Where its messages start from is not known until the phone reads for it ([keepSince]). */
    fun arm(w: PhoneWatch) = prefs.edit().putString(ARMED + w.key, w.spec).putLong(SINCE + w.key, -1).apply()

    /** The newest message there was when the phone began reading for this watch: nothing that old or older ever matches. */
    fun since(key: String): Long = prefs.getLong(SINCE + key, -1)

    fun keepSince(key: String, id: Long) = prefs.edit().putLong(SINCE + key, id).apply()

    /** A watch that is on: a message watch only after the tap here, whatever HQ says; any other while HQ says it is waiting. */
    fun live(w: PhoneWatch): Boolean = if (w.readsMessages) armed(w) && !ended(w.key) else w.status == WatchRules.WATCHING && !ended(w.key)

    /** Set once a watch that fires once has fired, so it cannot fire again before HQ's next list. */
    fun end(key: String) = prefs.edit().putBoolean(ENDED + key, true).apply()

    fun ended(key: String): Boolean = prefs.getBoolean(ENDED + key, false)

    var smsSeen: Long
        get() = prefs.getLong(SMS_SEEN, -1)
        set(v) = prefs.edit().putLong(SMS_SEEN, v).apply()

    fun battery(key: String): BatteryMemory {
        val kept = prefs.getString(BATTERY + key, null)?.split(',') ?: return BatteryMemory()
        return BatteryMemory(kept.getOrNull(0)?.toBooleanStrictOrNull(), kept.getOrNull(1) == "true")
    }

    fun keepBattery(key: String, m: BatteryMemory) = prefs.edit().putString(BATTERY + key, "${m.plugged},${m.toldLow}").apply()

    fun lastFired(key: String): Long = prefs.getLong(FIRED + key, 0)

    fun keepFired(key: String, at: Long) = prefs.edit().putLong(FIRED + key, at).apply()

    /** Firings HQ has not heard of: one key for each, oldest first. */
    fun unreported(): List<String> {
        val rows = runCatching { JSONArray(prefs.getString(UNREPORTED, "[]")) }.getOrNull() ?: return emptyList()
        return (0 until rows.length()).map { rows.getString(it) }
    }

    fun queueReport(key: String) = keepReports((unreported() + key).takeLast(MAX_UNREPORTED))

    fun reported(key: String) = unreported().let { all ->
        val at = all.indexOf(key)
        if (at >= 0) keepReports(all.filterIndexed { i, _ -> i != at })
    }

    private fun keepReports(keys: List<String>) = prefs.edit().putString(UNREPORTED, JSONArray(keys).toString()).apply()

    fun told(key: String): Boolean = prefs.getBoolean(TOLD + key, false)

    fun keepTold(key: String) = prefs.edit().putBoolean(TOLD + key, true).apply()

    /** Drops everything kept about watches HQ no longer lists. Returns their keys, so their notices can go too. */
    fun prune(listed: Set<String>, server: Boolean): List<String> {
        fun key(name: String): String? = PER_WATCH.firstOrNull { name.startsWith(it) }?.let { name.removePrefix(it) }
        val gone = prefs.all.keys.mapNotNull(::key).filter { it.startsWith(WatchRules.SERVER_PREFIX) == server && it !in listed }.toSet()
        if (gone.isNotEmpty()) {
            val edit = prefs.edit()
            gone.forEach { k -> PER_WATCH.forEach { edit.remove(it + k) } }
            edit.apply()
        }
        return gone.toList()
    }

    private fun list(server: Boolean) = if (server) "list_server" else "list_local"

    private companion object {
        const val FILE = "phone_watches"
        const val ARMED = "armed."
        const val SINCE = "since."
        const val ENDED = "ended."
        const val BATTERY = "battery."
        const val FIRED = "fired."
        const val TOLD = "told."
        const val SMS_SEEN = "sms_seen"
        const val UNREPORTED = "unreported"
        const val MAX_UNREPORTED = 100
        val PER_WATCH = listOf(ARMED, SINCE, ENDED, BATTERY, FIRED, TOLD)
    }
}
