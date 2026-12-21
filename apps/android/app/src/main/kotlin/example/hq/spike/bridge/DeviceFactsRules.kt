package example.hq.spike.bridge

import android.os.BatteryManager

/**
 * What this phone says about itself to the HQ it runs (`docs/plans/host-state-tools.md`, slice S2): the readings only Android's
 * own APIs can give (battery, charge type, power saver, thermal status, network kind, free memory), as the `MachineFacts` shape the
 * hub reads. Pure: no `Context`, so each rule has a JVM test. Every value is a number, a boolean or a word from a closed list, and
 * a reading the system did not give is left out, never written as zero. Nothing here names a place, a network, an app or a person.
 */
object DeviceFactsRules {
    const val FILE = "device-facts.json"

    /** The hub drops the request file next to the report when it wants a reading now. */
    const val WANT = "device-facts.want"

    /** The report is rewritten at most this often on a change; a request from the hub may go sooner. */
    const val MIN_GAP_MS = 30_000L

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

    /** One reading of the phone; a part that could not be read is null and does not appear in the report. */
    data class Reading(
        val atSecs: Long,
        val power: Power?,
        val throttled: Boolean?,
        val net: Net?,
        val memoryFreePercent: Double?,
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
        val body = (listOf("\"schema\":1", "\"platform\":\"android\"", "\"taken_at\":${r.atSecs}") + parts +
            listOf("\"parts_at\":{${at.joinToString(",")}}")).joinToString(",")
        return "{$body}"
    }

    /** Whether a write is allowed now: the first one, one a request asked for, or one after the minimum gap. */
    fun mayWrite(lastWriteMs: Long, nowMs: Long, requested: Boolean): Boolean =
        lastWriteMs <= 0 || nowMs - lastWriteMs >= (if (requested) 5_000L else MIN_GAP_MS)
}
