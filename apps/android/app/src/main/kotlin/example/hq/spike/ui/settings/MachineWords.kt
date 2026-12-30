package example.hq.spike.ui.settings

import example.hq.spike.R
import example.hq.spike.ui.shell.Words
import java.time.Instant
import java.time.ZoneId
import kotlin.math.roundToLong
import org.json.JSONObject

/** One machine as Settings shows it: what it is called, whether it answers, then what it is and how it is doing. */
data class MachineCard(
    val id: String,
    val name: String,
    val tag: String?,
    val status: String,
    val on: Boolean,
    val details: List<String>,
    val warnings: List<String>,
    /** Whether this paired computer may open all of HQ; null for a machine that holds no key to it. */
    val fullAccess: Boolean? = null,
)

/** The words of the machines list, built from `/api/machines`. Anything a machine did not say has no line. */
object MachineWords {
    private const val GB = 1024.0 * 1024.0 * 1024.0

    /** The programs worth naming on a machine: the ones that can do work for HQ. */
    private val AGENTS = setOf("claude", "codex", "copilot", "gemini", "cursor-agent", "agy", "pi")

    fun cards(w: Words, body: JSONObject?, now: Instant = Instant.now(), zone: ZoneId = ZoneId.systemDefault()): List<MachineCard> {
        val a = body?.optJSONArray("machines") ?: return emptyList()
        return (0 until a.length()).mapNotNull { i -> a.optJSONObject(i)?.let { card(w, it, now, zone) } }
    }

    private fun card(w: Words, m: JSONObject, now: Instant, zone: ZoneId): MachineCard {
        val id = m.word("id").orEmpty()
        val here = m.optBoolean("this_hq")
        val status = m.word("status").orEmpty()
        val on = status == "ok" || status == "stale" || status == "unsupported"
        val name = if (id == "this-device" || id == "native") w.s(R.string.settings_this_phone) else m.word("name") ?: id
        val tags = listOfNotNull(
            w.s(R.string.machine_hq_here).takeIf { here },
            w.s(R.string.settings_default).takeIf { m.optBoolean("default") },
        )
        val warnings = m.optJSONArray("problems")?.let { p -> (0 until p.length()).map { p.optString(it) }.filter { it.isNotBlank() } }.orEmpty()
        return MachineCard(
            id = id,
            name = name,
            tag = tags.joinToString(" · ").ifEmpty { null },
            status = statusLine(w, status, m.count("last_seen"), now, zone),
            on = on,
            details = listOfNotNull(hardware(w, m), m.word("os"), state(w, m), software(w, m)),
            warnings = if (status == "not_reported") warnings + w.s(R.string.machine_never_help) else warnings,
            fullAccess = m.word("access")?.let { it == "full" },
        )
    }

    private fun statusLine(w: Words, status: String, lastSeen: Long?, now: Instant, zone: ZoneId): String = when (status) {
        "ok" -> w.s(R.string.machine_status_on)
        "stale" -> w.s(R.string.machine_status_stale)
        "unsupported" -> w.s(R.string.machine_status_old_build)
        "not_reported" -> w.s(R.string.machine_status_never)
        "unchecked" -> w.s(R.string.machine_status_new)
        else -> lastSeen?.let { w.s(R.string.machine_status_offline, w.clockOrDay(Instant.ofEpochSecond(it), now, zone)) }
            ?: w.s(R.string.machine_status_offline_unseen)
    }

    /** "MacBook Air · Apple M2 · 8 cores · 16 GB memory". */
    private fun hardware(w: Words, m: JSONObject): String? = listOfNotNull(
        m.word("model"),
        m.word("chip"),
        m.count("cpus")?.takeIf { it > 0 }?.let { w.n(R.plurals.machine_cores, it.toInt(), it.toString()) },
        m.count("memory_bytes")?.let { w.s(R.string.machine_memory, size(w, it)) },
    ).joinToString(" · ").ifEmpty { null }

    private fun state(w: Words, m: JSONObject): String? {
        val free = m.count("disk_free_bytes")
        val total = m.count("disk_total_bytes")
        val disk = if (free != null && total != null) w.s(R.string.machine_disk, size(w, free), size(w, total)) else null
        val battery = m.count("battery_percent")?.let {
            w.s(if (m.optBoolean("on_charger")) R.string.machine_battery_charging else R.string.machine_battery, it.toString())
        }
        val network = when (m.word("network")) {
            "wifi" -> w.s(R.string.machine_wifi)
            "ethernet" -> w.s(R.string.machine_cable)
            "cellular" -> w.s(R.string.machine_mobile_data)
            else -> null
        }
        return listOfNotNull(disk, battery, network).joinToString(" · ").ifEmpty { null }
    }

    private fun software(w: Words, m: JSONObject): String? {
        val version = m.word("version")?.let { w.s(R.string.machine_version, it) }
        val agents = m.optJSONArray("programs")?.let { p -> (0 until p.length()).map { p.optString(it) }.filter { it in AGENTS } }
            ?.takeIf { it.isNotEmpty() }?.let { w.s(R.string.machine_agents, it.joinToString(", ")) }
        return listOfNotNull(version, agents).joinToString(" · ").ifEmpty { null }
    }

    /** Whole gigabytes, as a machine is sold and as its free room is worth knowing. */
    private fun size(w: Words, bytes: Long): String = w.s(R.string.machine_gb, (bytes / GB).roundToLong().toString())

    private fun JSONObject.word(key: String): String? = if (isNull(key)) null else optString(key).takeIf { it.isNotBlank() }

    private fun JSONObject.count(key: String): Long? = if (isNull(key) || !has(key)) null else optLong(key)
}
