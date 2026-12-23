package online.agenthq.home

import java.io.File
import java.time.Instant
import java.time.ZoneId
import kotlin.math.abs
import kotlin.math.min
import kotlin.math.pow

internal const val SUGGESTED_CAP = 4
internal const val LAUNCH_LOG_CAP = 400
private const val MIN_LAUNCHES = 2
private const val HALF_LIFE_MS = 14.0 * 24 * 60 * 60 * 1000
private const val REOPEN_MS = 5 * 60 * 1000L

/** One app opened from this home screen. */
internal data class Launch(val id: String, val atMs: Long)

/**
 * The last apps opened from this home screen, oldest first. It only orders the suggested row, stays in
 * the launcher's private files, and is deleted when the row is turned off.
 */
internal data class LaunchLog(val launches: List<Launch> = emptyList()) {
    /** Going back to the app that was just open is the same visit, not a second one. */
    fun record(id: String, atMs: Long): LaunchLog {
        val last = launches.lastOrNull()
        if (last != null && last.id == id && atMs - last.atMs in 0 until REOPEN_MS) return this
        return LaunchLog((launches + Launch(id, atMs)).takeLast(LAUNCH_LOG_CAP))
    }

    /**
     * App ids, most likely wanted now first. A launch counts for more when it happened near this hour
     * of the day, and for half as much every two weeks. An app opened only once is left out.
     */
    fun rank(nowMs: Long, zone: ZoneId): List<String> {
        val hour = hourOfDay(nowMs, zone)
        val scores = HashMap<String, Double>()
        val counts = HashMap<String, Int>()
        for (launch in launches) {
            val age = (nowMs - launch.atMs).coerceAtLeast(0)
            val score = 0.5.pow(age / HALF_LIFE_MS) * hourWeight(hour, hourOfDay(launch.atMs, zone))
            scores[launch.id] = (scores[launch.id] ?: 0.0) + score
            counts[launch.id] = (counts[launch.id] ?: 0) + 1
        }
        return scores.entries.filter { counts.getValue(it.key) >= MIN_LAUNCHES }
            .sortedWith(compareByDescending<Map.Entry<String, Double>> { it.value }.thenBy { it.key })
            .map { it.key }
    }

    fun encode(): String = launches.joinToString("\n") { "${it.atMs}\t${it.id}" }

    companion object {
        fun decode(text: String): LaunchLog = LaunchLog(
            text.lineSequence().mapNotNull { line ->
                val at = line.substringBefore('\t').toLongOrNull() ?: return@mapNotNull null
                val id = line.substringAfter('\t', "").trim()
                if (id.isEmpty()) null else Launch(id, at)
            }.toList().takeLast(LAUNCH_LOG_CAP),
        )
    }
}

private fun hourOfDay(atMs: Long, zone: ZoneId): Int = Instant.ofEpochMilli(atMs).atZone(zone).hour

private fun hourWeight(now: Int, then: Int): Double {
    val apart = abs(now - then).let { min(it, 24 - it) }
    return when (apart) {
        0 -> 1.0
        1 -> 0.7
        2 -> 0.4
        else -> 0.1
    }
}

/** The ranked apps that are installed and not already one tap away in the dock. */
internal fun <T> suggestedApps(ranked: List<String>, installed: Map<String, T>, inDock: Set<String>): List<T> =
    ranked.asSequence().filter { it !in inDock }.mapNotNull(installed::get).take(SUGGESTED_CAP).toList()

internal class LaunchLogStore(filesDir: File) {
    private val file = File(filesDir, FILE)

    fun load(): LaunchLog = runCatching { LaunchLog.decode(file.readText()) }.getOrDefault(LaunchLog())

    @Synchronized
    fun save(log: LaunchLog): Boolean = runCatching { writeAtomically(file, log.encode()) }.isSuccess

    @Synchronized
    fun clear(): Boolean = !file.exists() || file.delete()

    companion object {
        const val FILE = "home-launches.tsv"
    }
}
