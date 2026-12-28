package example.hq.spike.bridge

import android.os.BatteryManager

/**
 * What this phone says about itself to the HQ it runs (`docs/plans/host-state-tools.md`, slice S2): the readings only Android's
 * own APIs can give (battery, charge type, power saver, thermal status, network kind, free memory, HQ's own data use), as the `MachineFacts` shape the
 * hub reads. Pure: no `Context`, so each rule has a JVM test. Every value is a number, a boolean or a word from a closed list, and
 * a reading the system did not give is left out, never written as zero. Nothing here names a place, a network, an app or a person.
 */
object DeviceFactsRules {
    const val FILE = "device-facts.json"

    /** The hub drops the request file next to the report when it wants a reading now. */
    const val WANT = "device-facts.want"

    /** The report is rewritten at most this often on a change; a request from the hub may go sooner. */
    const val MIN_GAP_MS = 30_000L

    /** The gap a request from the hub has to keep. */
    private const val ASKED_GAP_MS = 5_000L

    /** And at least this often while the hub runs, so the hub can tell a quiet phone from a stale file. */
    const val EVERY_MS = 5 * 60_000L

    /** What the battery broadcast says. Any field the system left out is null. */
    data class Power(
        val percent: Int?,
        val charging: Boolean?,
        val health: String?,
        val chargeType: String?,
        val tempCelsius: Double?,
        val saver: Boolean?,
    )

    data class Net(val kind: String, val metered: Boolean?)

    /** Bytes this app moved, by the kind of link. */
    data class Traffic(val mobile: Long, val wifi: Long)

    /** What downloading new versions of HQ cost, in the same periods as [DataUse]. Already counted in its totals. */
    data class Updates(val today: Traffic, val week: Traffic, val month: Traffic)

    /** HQ's own traffic: today, the last seven days (today included) and this calendar month. */
    data class DataUse(val atSecs: Long, val today: Traffic, val week: Traffic, val month: Traffic, val updates: Updates? = null)

    /** One slice of Android's history of this app's traffic. */
    data class Bucket(val startMs: Long, val endMs: Long, val bytes: Long)

    /** How long a reading of the history is reused: reading it on every battery change would cost more than it tells. */
    const val DATA_EVERY_MS = 10 * 60_000L

    /** Puts each slice in the periods its middle falls in, since Android's slices do not start at midnight. */
    fun dataUse(
        atSecs: Long, mobile: List<Bucket>, wifi: List<Bucket>, dayStartMs: Long, weekStartMs: Long, monthStartMs: Long,
        updates: Pair<List<Bucket>, List<Bucket>>? = null,
    ): DataUse {
        fun since(buckets: List<Bucket>, from: Long) = buckets.filter { it.startMs + (it.endMs - it.startMs) / 2 >= from }.sumOf { it.bytes }
        fun used(from: Long) = Traffic(since(mobile, from), since(wifi, from))
        val ofWhich = updates?.let { (m, w) ->
            fun used(from: Long) = Traffic(since(m, from), since(w, from))
            Updates(used(dayStartMs), used(weekStartMs), used(monthStartMs))
        }
        return DataUse(atSecs, used(dayStartMs), used(weekStartMs), used(monthStartMs), ofWhich)
    }

    /** One reading of the phone; a part that could not be read is null and does not appear in the report. */
    data class Reading(
        val atSecs: Long,
        val power: Power?,
        val throttled: Boolean?,
        val net: Net?,
        val memoryFreePercent: Double?,
        val data: DataUse? = null,
    )

    /** `BatteryManager.EXTRA_HEALTH`, in the words the hub knows; anything else is left out. */
    fun health(code: Int): String? = when (code) {
        BatteryManager.BATTERY_HEALTH_GOOD -> "good"
        BatteryManager.BATTERY_HEALTH_OVERHEAT -> "overheat"
        BatteryManager.BATTERY_HEALTH_DEAD -> "dead"
        BatteryManager.BATTERY_HEALTH_OVER_VOLTAGE -> "over_voltage"
        BatteryManager.BATTERY_HEALTH_COLD -> "cold"
        BatteryManager.BATTERY_HEALTH_UNSPECIFIED_FAILURE -> "failure"
        else -> null
    }

    /** `EXTRA_PLUGGED`: which kind of source is connected, or null when none or unknown. */
    fun chargeType(plugged: Int): String? = when {
        plugged and BatteryManager.BATTERY_PLUGGED_AC != 0 -> "ac"
        plugged and BatteryManager.BATTERY_PLUGGED_USB != 0 -> "usb"
        plugged and BatteryManager.BATTERY_PLUGGED_WIRELESS != 0 -> "wireless"
        else -> null
    }

    /** `EXTRA_TEMPERATURE` is tenths of a degree; the system's "no reading" is [Int.MIN_VALUE]. */
    fun tempCelsius(tenths: Int): Double? =
        if (tenths == Int.MIN_VALUE || tenths < -500 || tenths > 1500) null else tenths / 10.0

    /** Wi-Fi, cellular or ethernet; `metered` only when the system said so. */
    fun network(wifi: Boolean, cellular: Boolean, ethernet: Boolean, notMetered: Boolean?): Net {
        val kind = when {
            ethernet -> "ethernet"
            wifi -> "wifi"
            cellular -> "cellular"
            else -> "unknown"
        }
        return Net(kind, notMetered?.not())
    }

    /** Free memory as a percent of all, one decimal, or null when the system gave no total. */
    fun memoryFreePercent(avail: Long, total: Long): Double? =
        if (total <= 0 || avail < 0 || avail > total) null else Math.round(avail * 1000.0 / total) / 10.0

    /** `PowerManager.THERMAL_STATUS_MODERATE` (2) and above means the phone is slowing itself down. */
    fun throttled(thermalStatus: Int): Boolean? = if (thermalStatus < 0) null else thermalStatus >= 2

    fun percent(level: Int, scale: Int): Int? = PowerWatcher.percent(level, scale)

    /** The file's text, in the `MachineFacts` shape with the device's own part times. A reading with nothing in it still says when. */
    fun report(r: Reading): String {
        val parts = mutableListOf<String>()
        val at = mutableListOf<String>()
        r.power?.let { p ->
            val f = mutableListOf<String>()
            p.percent?.let { f += "\"battery_percent\":$it" }
            p.charging?.let { f += "\"on_charger\":$it" }
            p.health?.let { f += "\"health\":\"$it\"" }
            p.chargeType?.let { f += "\"charge_type\":\"$it\"" }
            p.saver?.let { f += "\"saver\":$it" }
            if (f.isNotEmpty()) {
                parts += "\"power\":{${f.joinToString(",")}}"
                at += "\"power\":${r.atSecs}"
            }
            val t = mutableListOf<String>()
            p.tempCelsius?.let { t += "\"celsius\":$it" }
            r.throttled?.let { t += "\"throttled\":$it" }
            if (t.isNotEmpty()) {
                parts += "\"thermal\":{${t.joinToString(",")}}"
                at += "\"thermal\":${r.atSecs}"
            }
        } ?: r.throttled?.let {
            parts += "\"thermal\":{\"throttled\":$it}"
            at += "\"thermal\":${r.atSecs}"
        }
        r.memoryFreePercent?.let {
            parts += "\"memory\":{\"free_percent\":$it}"
            at += "\"memory\":${r.atSecs}"
        }
        r.net?.let { n ->
            val m = n.metered?.let { ",\"metered\":$it" } ?: ""
            parts += "\"network\":{\"kind\":\"${n.kind}\"$m}"
            at += "\"network\":${r.atSecs}"
        }
        r.data?.let { d ->
            fun used(t: Traffic) = "{\"mobile_bytes\":${t.mobile},\"wifi_bytes\":${t.wifi}}"
            val updates = d.updates?.let { u -> ",\"updates\":{\"today\":${used(u.today)},\"last_7_days\":${used(u.week)},\"this_month\":${used(u.month)}}" }.orEmpty()
            parts += "\"data_use\":{\"today\":${used(d.today)},\"last_7_days\":${used(d.week)},\"this_month\":${used(d.month)}$updates}"
            at += "\"data_use\":${d.atSecs}"
        }
        val body = (listOf("\"schema\":1", "\"platform\":\"android\"", "\"taken_at\":${r.atSecs}") + parts +
            listOf("\"parts_at\":{${at.joinToString(",")}}")).joinToString(",")
        return "{$body}"
    }

    /**
     * How long until the next report: none for the first one or when the clock was set back, else what is left of the gap that
     * applies, the shortest for one hq asked for, then for one after a change, then the usual time.
     */
    fun waitMs(lastWriteMs: Long, nowMs: Long, asked: Boolean, changed: Boolean): Long {
        if (lastWriteMs <= 0 || nowMs < lastWriteMs) return 0
        val gap = if (asked) ASKED_GAP_MS else if (changed) MIN_GAP_MS else EVERY_MS
        return (gap - (nowMs - lastWriteMs)).coerceAtLeast(0)
    }
}
