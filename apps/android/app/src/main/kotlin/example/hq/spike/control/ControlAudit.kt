package example.hq.spike.control

import java.time.Instant

/**
 * One line of the phone-control audit, kept to ids and codes. There is no field that can hold a sentence: the action is a
 * machine name checked by [ControlCore.validActionId] (anything else is recorded as `unknown`), and the rest are enums. No
 * screen text, notification text, app name or usage can reach a line, because there is nowhere to put it.
 */
data class AuditLine(val atMs: Long, val rung: Rung, val action: String, val phase: Phase, val outcome: Outcome) {
    enum class Phase { Asked, Started, Finished, Stopped }
    enum class Outcome { Ok, Refused, Failed, Denied, Expired, None }

    /** `2026-12-18T21:00:00Z rung3 adb.grant started none`: five words, no spaces inside any of them. */
    fun render(): String = "${Instant.ofEpochMilli(atMs)} rung${rung.number} ${safeAction(action)} ${phase.name.lowercase()} ${outcome.name.lowercase()}"

    companion object {
        const val UNKNOWN = "unknown"
        fun safeAction(id: String): String = if (ControlCore.validActionId(id)) id else UNKNOWN

        /** Reads a rendered line back, or null for anything that is not exactly the five fields. */
        fun parse(line: String): AuditLine? {
            val p = line.split(' ')
            if (p.size != 5) return null
            val at = runCatching { Instant.parse(p[0]).toEpochMilli() }.getOrNull() ?: return null
            val rung = p[1].removePrefix("rung").toIntOrNull()?.let(Rung::of) ?: return null
            val phase = Phase.entries.firstOrNull { it.name.equals(p[3], true) } ?: return null
            val outcome = Outcome.entries.firstOrNull { it.name.equals(p[4], true) } ?: return null
            if (p[2] != safeAction(p[2])) return null
            return AuditLine(at, rung, p[2], phase, outcome)
        }
    }
}

/**
 * Lines waiting to go to the owner's vault. Bounded, so a long outage cannot grow it without end: the oldest are dropped
 * first. Pure; [ControlAuditFile] keeps it on disk and [ControlAuditFlush] sends it.
 */
class AuditQueue(private val limit: Int = LIMIT, lines: List<String> = emptyList()) {
    private val items = ArrayDeque(lines.takeLast(limit))

    @Synchronized fun add(line: AuditLine) {
        items.addLast(line.render())
        while (items.size > limit) items.removeFirst()
    }

    @Synchronized fun snapshot(): List<String> = items.toList()

    /** Forgets the first [n] lines, the ones a flush has just written. */
    @Synchronized fun drop(n: Int) { repeat(minOf(n, items.size)) { items.removeFirst() } }

    companion object { const val LIMIT = 500 }
}

/** The vault calls the flush needs, so it is tested without a server. */
interface AuditVault {
    /** The note's text and hash, or null when there is no note at [path]. */
    suspend fun read(path: String): Pair<String, String?>?
    /** Makes the note and returns the path it was given. */
    suspend fun create(folder: String, title: String, content: String): String
    suspend fun save(path: String, content: String, base: String?)
}

/** Where each month's note ended up, so a later flush appends to it instead of making another. */
interface AuditPaths {
    fun get(month: String): String?
    fun put(month: String, path: String)
}

/**
 * Sends queued lines to the owner's vault: one note a month under `_system/phone-control/`, a bullet per line. Returns how
 * many lines were written. A month that fails stays queued (the caller drops only what was written).
 */
object ControlAuditFlush {
    const val FOLDER = "_system/phone-control"
    private const val HEADER = "# Phone control audit\n\nOne line per event: time, rung, action, phase, outcome. Ids and codes only.\n"

    fun month(atMs: Long): String = Instant.ofEpochMilli(atMs).toString().take(7)

    /** [lines] oldest first. Writes whole months in order and stops at the first one that fails, so the rest stay queued in order. */
    suspend fun run(lines: List<String>, vault: AuditVault, paths: AuditPaths): Int {
        var written = 0
        val groups = lines.map { it to AuditLine.parse(it) }
        // A line that does not parse is dropped from the queue rather than blocking it; it can only have come from damage.
        var i = 0
        while (i < groups.size) {
            val m = groups[i].second?.let { month(it.atMs) }
            if (m == null) { written++; i++; continue }
            var j = i
            while (j < groups.size && groups[j].second?.let { month(it.atMs) } == m) j++
            val chunk = groups.subList(i, j).map { it.first }
            if (!append(m, chunk, vault, paths)) break
            written += chunk.size
            i = j
        }
        return written
    }

    private suspend fun append(month: String, chunk: List<String>, vault: AuditVault, paths: AuditPaths): Boolean = try {
        val bullets = chunk.joinToString("\n") { "- $it" }
        val known = paths.get(month)
        val existing = known?.let { vault.read(it) }
        if (known != null && existing != null) {
            vault.save(known, existing.first.trimEnd() + "\n" + bullets + "\n", existing.second)
        } else {
            val path = vault.create(FOLDER, "audit-$month", HEADER + "\n" + bullets + "\n")
            paths.put(month, path)
        }
        true
    } catch (e: java.io.IOException) {
        false
    }
}
